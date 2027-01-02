//! Machine-readable allowlist of user-settable config keys.
//!
//! This is the single source of truth shared by `voxtype config set/unset/get`,
//! `voxtype config schema --json`, and any external settings panel (the
//! Omarchy/Quickshell panel is the first consumer). Entries mirror the rows
//! the `voxtype configure` TUI renders, so the two surfaces can't disagree
//! about which keys exist or which values are legal. Where the schema is
//! deliberately ahead of the TUI, the entry says so at its definition.
//!
//! Three invariants hold, and each is pinned by a test at the bottom of this
//! file:
//!
//! 1. Every [`KeySpec`] has a matching arm in [`resolve`], so `value` in the
//!    JSON schema is always the effective runtime value rather than a guess.
//!    This is what catches keys that the TUI writes but the config loader
//!    never reads — voxtype's config has no `deny_unknown_fields`, so a
//!    write to a nonexistent path succeeds silently and only a read-back
//!    exposes it.
//! 2. Every [`KeySpec`] round-trips: a sample value written through
//!    [`apply`] parses back through `load_config` and resolves to what we
//!    wrote.
//! 3. Every `Enum` choice deserializes into the real config structs.

use std::path::Path;

use serde_json::{json, Map, Value as Json};

use super::{ActivationMode, Config, LanguageConfig};
use crate::tui::ConfigEditor;

/// Version of the `voxtype config schema --json` document shape. Bump when
/// the envelope changes in a way a consumer must notice.
pub const SCHEMA_VERSION: u32 = 1;

/// Sections, in the order the TUI sidebar shows them. Used to group the
/// human-readable `voxtype config schema` table.
pub const SECTIONS: &[&str] = &[
    "Local",
    "Cloud",
    "Hotkey",
    "Audio",
    "Voice detection",
    "Output",
    "Text cleanup",
    "Notifications",
    "On-screen display",
    "Status",
    "Meeting",
    "History",
    "Advanced",
];

/// Map a legacy section name to its current Option B section.
pub fn section_alias(name: &str) -> &str {
    if name.eq_ignore_ascii_case("Engine") {
        "Local"
    } else {
        name
    }
}

/// Effective section for a key spec: routes `"Engine"` keys into `"Local"` or
/// `"Cloud"` based on `EngineInfo.location` (and Whisper's `remote_*` keys +
/// `dictation.cloud_engine` into `"Cloud"`).
pub fn effective_section(spec: &KeySpec) -> &'static str {
    if spec.section != "Engine" {
        return spec.section;
    }
    if spec.key == "dictation.cloud_engine" || spec.key.starts_with("whisper.remote_") {
        return "Cloud";
    }
    if let Some(engine_name) = spec.engine {
        if let Ok(engine) = engine_name.parse::<super::TranscriptionEngine>() {
            if engine.info().location == super::EngineLocation::Cloud {
                return "Cloud";
            }
        }
    }
    "Local"
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum KeyType {
    Bool,
    Int {
        min: i64,
        max: i64,
    },
    Float {
        min: f64,
        max: f64,
    },
    String,
    /// A TOML string array edited as comma-separated text.
    StringList,
    /// Closed set of values. `open` means the listed choices are the useful
    /// presets but any non-empty string is accepted — used where the config
    /// field is a free-form string that also has canonical values (an evdev
    /// key name, a sound theme that may be a directory path). A UI should
    /// render these as an editable combo box rather than a fixed picker.
    Enum {
        choices: &'static [&'static str],
        open: bool,
    },
    /// Any string; the legal set is discovered at runtime via
    /// `voxtype info <source> --json`. Never rejected at set time, because
    /// the daemon's view of models/devices can differ from ours.
    DynamicEnum {
        source: &'static str,
    },
    /// A dotted-tail map, e.g. `text.replacements.<from>`. These are not
    /// enumerated as individual keys; the schema exposes the whole map
    /// separately.
    MapString,
    /// A dotted-tail map of finite non-negative floats, e.g.
    /// `whisper.language_weights.<lang>`.
    MapFloat,
}

impl KeyType {
    /// The `type` discriminator in the JSON schema document.
    pub fn tag(self) -> &'static str {
        match self {
            KeyType::Bool => "bool",
            KeyType::Int { .. } => "int",
            KeyType::Float { .. } => "float",
            KeyType::String => "string",
            KeyType::StringList => "string_list",
            KeyType::Enum { .. } => "enum",
            KeyType::DynamicEnum { .. } => "dynamic_enum",
            KeyType::MapString => "map_string",
            KeyType::MapFloat => "map_float",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct KeySpec {
    /// Dotted TOML path, e.g. `audio.feedback.volume`.
    pub key: &'static str,
    /// Table portion for [`ConfigEditor`] (`""` for a root key).
    pub table: &'static str,
    pub field: &'static str,
    pub ty: KeyType,
    pub section: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    /// Set when the key only has an effect while the root `engine` equals
    /// this value.
    pub engine: Option<&'static str>,
    /// Cargo feature that must be compiled in for the key to do anything.
    pub requires_feature: Option<&'static str>,
    pub restart_required: bool,
    /// Set when the key only applies to an ONNX model of its engine and has no
    /// effect while that engine's configured model is a `.gguf` file. UIs hide
    /// such keys for a GGUF model.
    pub onnx_model_only: bool,
}

const fn spec(
    key: &'static str,
    table: &'static str,
    field: &'static str,
    ty: KeyType,
    section: &'static str,
    label: &'static str,
    description: &'static str,
) -> KeySpec {
    KeySpec {
        key,
        table,
        field,
        ty,
        section,
        label,
        description,
        engine: None,
        requires_feature: None,
        restart_required: true,
        onnx_model_only: false,
    }
}

impl KeySpec {
    const fn for_engine(mut self, engine: &'static str) -> Self {
        self.engine = Some(engine);
        self
    }

    /// Mark the key as belonging to an optionally-compiled engine: it is both
    /// engine-scoped and feature-gated under the same name.
    const fn for_onnx_engine(mut self, engine: &'static str) -> Self {
        self.engine = Some(engine);
        self.requires_feature = Some(engine);
        self
    }

    const fn onnx_model_only(mut self) -> Self {
        self.onnx_model_only = true;
        self
    }

    const fn gated(mut self, feature: &'static str) -> Self {
        self.requires_feature = Some(feature);
        self
    }

    const fn live(mut self) -> Self {
        self.restart_required = false;
        self
    }

    /// Is the Cargo feature this key depends on compiled into this binary?
    pub fn compiled(&self) -> bool {
        match self.requires_feature {
            None => true,
            Some(f) => feature_compiled(f),
        }
    }
}

/// Was this binary built with `feature`?
///
/// Only features that gate config keys are listed. Pinned against
/// [`crate::config_set::engine_feature_compiled`] by a test so the two
/// `cfg!` blocks can't drift.
// In a build with every listed feature (the ONNX release binaries, which also
// carry the GGUF client) each arm is `true`, and clippy would rewrite this as
// `matches!`, hiding the per-feature mapping the other builds depend on.
#[allow(clippy::match_like_matches_macro)]
pub fn feature_compiled(feature: &str) -> bool {
    match feature {
        "parakeet" | "cohere" | "gguf" => true,
        "moonshine" | "sensevoice" | "paraformer" | "dolphin" | "omnilingual" => false,
        "openvino" => cfg!(feature = "openvino-whisper"),
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Choice lists. Each mirrors the corresponding `*_CHOICES` const in src/tui/.
// ---------------------------------------------------------------------------

/// Engines `voxtype config set engine` accepts. Mirrors `ENGINE_CHOICES` in
/// `src/tui/engine.rs` and [`crate::config_set::ENGINE_NAMES`]. Note this is
/// deliberately narrower than [`super::TranscriptionEngine`], which also has
/// a `Soniox` variant that neither the TUI picker nor `config set engine`
/// offers today. `Xai` is in ENGINE_NAMES (cloud, but settable).
const ENGINE_CHOICES: &[&str] = crate::config_set::ENGINE_NAMES;

const WHISPER_MODE_CHOICES: &[&str] = &["local", "remote", "cli"];
const REMOTE_PROVIDER_CHOICES: &[&str] = super::REMOTE_PROVIDER_IDS;
const REMOTE_AUDIO_FORMAT_CHOICES: &[&str] = &["wav", "opus"];
const WHISPER_LANG_CHOICES: &[&str] = &[
    "auto", "en", "fr", "de", "it", "es", "pt", "nl", "pl", "zh", "ja", "ko", "ru", "ar",
];
/// Presets for `text.language`. Any language code is accepted.
const TEXT_LANG_CHOICES: &[&str] = WHISPER_LANG_CHOICES;
/// Same list as the TUI's `DEEPGRAM_LANG_CHOICES`.
const DEEPGRAM_LANG_CHOICES: &[&str] = &[
    "en", "auto", "multi", "es", "fr", "de", "it", "pt", "nl", "hi", "ja", "ru",
];
const SENSEVOICE_LANG_CHOICES: &[&str] = &["auto", "zh", "en", "ja", "ko", "yue"];
const COHERE_LANG_CHOICES: &[&str] = super::COHERE_LANGUAGE_CHOICES;
const OPENVINO_DEVICE_CHOICES: &[&str] = &["NPU", "GPU", "CPU", "AUTO"];
const PARAKEET_MODEL_TYPE_CHOICES: &[&str] = &["tdt", "ctc"];

const HOTKEY_MODE_CHOICES: &[&str] = &["push_to_talk", "toggle"];
const HOTKEY_KEY_CHOICES: &[&str] = &[
    "HOME",
    "PAUSE",
    "SCROLLLOCK",
    "INSERT",
    "MENU",
    "F13",
    "F14",
    "F15",
    "F16",
    "RIGHTCTRL",
    "RIGHTALT",
    "RIGHTMETA",
    "CAPSLOCK",
];
const HOTKEY_CANCEL_CHOICES: &[&str] = &["ESC", "BACKSPACE", "F12", "DELETE", "END"];
const HOTKEY_PASTE_LAST_CHOICES: &[&str] = &["CTRL+ALT+V", "F9", "F10", "SUPER+ALT+V"];
const HOTKEY_MODIFIER_CHOICES: &[&str] =
    &["LEFTSHIFT", "RIGHTSHIFT", "LEFTCTRL", "LEFTALT", "LEFTMETA"];

const FEEDBACK_THEME_CHOICES: &[&str] = &["default", "subtle", "mechanical"];
const OUTPUT_MODE_CHOICES: &[&str] = &["type", "clipboard", "paste", "file"];
const VAD_BACKEND_CHOICES: &[&str] = &["auto", "energy", "whisper"];
const LOOPBACK_CHOICES: &[&str] = &["auto", "disabled"];
const ECHO_CANCEL_CHOICES: &[&str] = &["auto", "webrtc", "gtcrn", "disabled"];

const OSD_FRONTEND_CHOICES: &[&str] = &["auto", "gtk4", "native", "quickshell"];
/// `auto` is absent on purpose: the config field is `Option`, and "auto"
/// means absent. Use `voxtype config unset osd.palette`.
const OSD_PALETTE_CHOICES: &[&str] = &["omarchy", "fallback", "package", "custom"];
/// Canonical hints only — any palette role name or literal color is accepted.
const OSD_FRAME_BACKGROUND_CHOICES: &[&str] = &["background", "none"];
const OSD_FRAME_BORDER_CHOICES: &[&str] = &["state", "accent", "aura", "none"];
const OSD_LAYOUT_CHOICES: &[&str] = &[
    "compact", "wide", "minimal", "pill", "shell", "tile", "orb", "custom",
];
const OSD_POSITION_CHOICES: &[&str] = &[
    "bottom-center",
    "top-center",
    "bottom-left",
    "bottom-right",
    "top-left",
    "top-right",
];

const ICON_THEME_CHOICES: &[&str] = &[
    "emoji",
    "nerd-font",
    "material",
    "phosphor",
    "codicons",
    "omarchy",
    "minimal",
    "dots",
    "arrows",
    "text",
];

/// Old names a closed key still accepts, written as their current name.
/// They are not offered as choices; a config that still holds one loads as
/// before, since the field itself is a plain string.
fn choice_alias(key: &str, raw: &str) -> Option<&'static str> {
    match (key, raw) {
        // Renamed in 1.3.0 before release: "aec" and "off" shipped in test
        // builds.
        ("meeting.audio.echo_cancel", "aec") => Some("webrtc"),
        ("meeting.audio.echo_cancel", "off") => Some("disabled"),
        _ => None,
    }
}

const fn closed(choices: &'static [&'static str]) -> KeyType {
    KeyType::Enum {
        choices,
        open: false,
    }
}

const fn open(choices: &'static [&'static str]) -> KeyType {
    KeyType::Enum {
        choices,
        open: true,
    }
}

/// The dotted prefix of the string map key family (`text.replacements.<from>`).
pub const REPLACEMENTS_TABLE: &str = "text.replacements";

/// The dotted prefix of the language-weight map family (`whisper.language_weights.<lang>`).
pub const LANGUAGE_WEIGHTS_TABLE: &str = "whisper.language_weights";

// ---------------------------------------------------------------------------
// The allowlist.
// ---------------------------------------------------------------------------

const DICTATION_SOURCE_CHOICES: &[&str] = super::DictationSource::NAMES;
const FILE_MODE_CHOICES: &[&str] = &["overwrite", "append"];
const URGENCY_CHOICES: &[&str] = &["low", "normal", "critical"];
const PASTE_KEY_CHOICES: &[&str] = &["auto", "shift+insert", "ctrl+v", "ctrl+shift+v", "super+v"];
const STATE_FILE_CHOICES: &[&str] = &["auto", "disabled"];
const MEETING_STORAGE_CHOICES: &[&str] = &["auto"];
const DIARIZATION_BACKEND_CHOICES: &[&str] = &["simple", "ml", "hybrid"];
const SUMMARY_BACKEND_CHOICES: &[&str] =
    &["agent", "local", "remote", "disabled", "omarchy", "openai"];
const POST_PROCESS_BACKEND_CHOICES: &[&str] = &["command", "omarchy", "openai"];
const ASSISTANT_AGENT_CHOICES: &[&str] = crate::meeting::assistant::SUPPORTED_AGENTS;

pub const CONFIG_KEYS: &[KeySpec] = &[
    // -- Engine -------------------------------------------------------------
    spec(
        "engine",
        "",
        "engine",
        closed(ENGINE_CHOICES),
        "Engine",
        "Engine",
        "Which ASR engine transcribes your audio. Non-whisper engines must be compiled into the binary.",
    ),
    // The flipper and its two setups. Read again by a running daemon before
    // each recording, so flipping needs no restart.
    spec(
        "dictation.source",
        "dictation",
        "source",
        closed(DICTATION_SOURCE_CHOICES),
        "Engine",
        "Dictation",
        "Local dictates with a model on this machine. Cloud sends audio to the cloud engine. Unset follows the engine key.",
    )
    .live(),
    spec(
        "dictation.local_engine",
        "dictation",
        "local_engine",
        KeyType::DynamicEnum {
            source: "local_engines",
        },
        "Engine",
        "Local engine",
        "The engine Local dictates with. Its model and settings stay in its own section.",
    )
    .live(),
    spec(
        "dictation.cloud_engine",
        "dictation",
        "cloud_engine",
        KeyType::DynamicEnum {
            source: "cloud_engines",
        },
        "Engine",
        "Provider",
        "The engine Cloud dictates with: a cloud provider, or remote for an OpenAI-compatible server.",
    )
    .live(),
    spec(
        "dictation.local_fallback",
        "dictation",
        "local_fallback",
        KeyType::Bool,
        "Engine",
        "Local fallback",
        "Fall back to the configured local engine when a cloud provider fails transiently (network error, timeout, 408/429/5xx).",
    ),
    spec(
        "dictation.fallback_on_empty",
        "dictation",
        "fallback_on_empty",
        KeyType::Bool,
        "Engine",
        "Fallback on empty",
        "When local fallback is on and a cloud provider returns an empty transcript, retry locally.",
    ),
    // whisper
    spec(
        "whisper.model",
        "whisper",
        "model",
        KeyType::DynamicEnum { source: "models" },
        "Engine",
        "Model",
        "Whisper model name (tiny, base.en, large-v3-turbo, ...) or an absolute path to a .bin file.",
    )
    .for_engine("whisper"),
    // Paired with `hotkey.model_modifier`: the modifier picks this model for
    // one recording. Listed here rather than under Advanced because it is a
    // model picker like `whisper.model`, and without it the modifier key is
    // settable with no way to say what it switches to. The `voxtype configure`
    // TUI has no row for this one yet.
    spec(
        "whisper.secondary_model",
        "whisper",
        "secondary_model",
        KeyType::DynamicEnum { source: "models" },
        "Engine",
        "Secondary model",
        "Model used for recordings started while hotkey.model_modifier is held. Unset means the modifier has no effect.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.mode",
        "whisper",
        "mode",
        closed(WHISPER_MODE_CHOICES),
        "Engine",
        "Runs",
        "How whisper runs: in-process (local), against an OpenAI-compatible API (remote), or via the whisper-cli subprocess (cli).",
    )
    .for_engine("whisper"),
    spec(
        "whisper.language",
        "whisper",
        "language",
        open(WHISPER_LANG_CHOICES),
        "Engine",
        "Language",
        "Spoken language code, or auto to detect. A comma-separated list constrains auto-detection to those languages.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.language_weights.<lang>",
        LANGUAGE_WEIGHTS_TABLE,
        "<lang>",
        KeyType::MapFloat,
        "Engine",
        "Language weights",
        "Per-language score multipliers for constrained Whisper language detection (finite non-negative floats; missing languages default to 1.0).",
    )
    .for_engine("whisper"),
    spec(
        "whisper.translate",
        "whisper",
        "translate",
        KeyType::Bool,
        "Engine",
        "Translate to English",
        "Translate non-English speech into English instead of transcribing it verbatim.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.threads",
        "whisper",
        "threads",
        KeyType::Int { min: 1, max: 256 },
        "Engine",
        "Threads",
        "CPU threads for inference. Unset lets whisper.cpp pick.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.initial_prompt",
        "whisper",
        "initial_prompt",
        KeyType::String,
        "Engine",
        "Initial prompt",
        "Text prepended to whisper's context to bias vocabulary and spelling.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.remote_endpoint",
        "whisper",
        "remote_endpoint",
        KeyType::String,
        "Engine",
        "Remote endpoint",
        "Base URL of an OpenAI-compatible transcription API. Only used when mode = remote.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.remote_path",
        "whisper",
        "remote_path",
        KeyType::String,
        "Engine",
        "Remote request path",
        "Request path appended to remote_endpoint. Defaults to the OpenAI paths; set to /inference for a stock whisper.cpp server.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.remote_provider",
        "whisper",
        "remote_provider",
        closed(REMOTE_PROVIDER_CHOICES),
        "Engine",
        "Remote provider",
        "Hosted provider preset (groq, openai, together, mistral). Fills in the endpoint, model and key variable; any remote_* setting that is also set wins. Unset means no preset. Only used when mode = remote.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.remote_api_key_file",
        "whisper",
        "remote_api_key_file",
        KeyType::String,
        "Engine",
        "Remote API key file",
        "File holding the remote API key, so the key stays out of config.toml. remote_api_key, VOXTYPE_WHISPER_API_KEY and, with a preset, the provider's environment variables take precedence.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.remote_fallback",
        "whisper",
        "remote_fallback",
        KeyType::Bool,
        "Engine",
        "Local fallback",
        "When the remote server is unreachable (no connection, timeout, 5xx, 408 or 429), transcribe with the local model instead. Other errors, such as a rejected key, still fail. Off by default.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.remote_api_key",
        "whisper",
        "remote_api_key",
        KeyType::String,
        "Engine",
        "Remote API key",
        "Bearer token for the remote transcription endpoint.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.remote_model",
        "whisper",
        "remote_model",
        KeyType::String,
        "Engine",
        "Remote model",
        "Model name to request from the remote endpoint (e.g. whisper-1).",
    )
    .for_engine("whisper"),
    spec(
        "whisper.remote_keywords",
        "whisper",
        "remote_keywords",
        KeyType::StringList,
        "Engine",
        "Remote keywords",
        "Keyword hints sent as keywords[] to OpenAI gpt-transcribe models. Ignored for other models and endpoints.",
    )
    .for_engine("whisper"),
    // deepgram. There is no `api_key`: the key comes from DEEPGRAM_API_KEY,
    // a key file or a systemd credential, never from config.toml. (Soniox's `api_key`
    // predates this and is listed.)
    spec(
        "deepgram.api_key_file",
        "deepgram",
        "api_key_file",
        KeyType::String,
        "Engine",
        "API key file",
        "A file holding the Deepgram API key and nothing else. DEEPGRAM_API_KEY or \
         VOXTYPE_DEEPGRAM_API_KEY take precedence. Unset, voxtype also reads a systemd \
         credential and ~/.config/voxtype/keys/deepgram. The key never goes in config.toml.",
    )
    .for_engine("deepgram"),
    spec(
        "deepgram.model",
        "deepgram",
        "model",
        KeyType::String,
        "Engine",
        "Model",
        "Deepgram model identifier (nova-3 by default).",
    )
    .for_engine("deepgram"),
    spec(
        "deepgram.language",
        "deepgram",
        "language",
        open(DEEPGRAM_LANG_CHOICES),
        "Engine",
        "Language",
        "BCP-47 language code, auto for detection, or multi for multilingual recognition.",
    )
    .for_engine("deepgram"),
    spec(
        "deepgram.smart_format",
        "deepgram",
        "smart_format",
        KeyType::Bool,
        "Engine",
        "Smart format",
        "Format dates, numbers, punctuation, and other entities in the transcript.",
    )
    .for_engine("deepgram"),
    spec(
        "deepgram.mip_opt_out",
        "deepgram",
        "mip_opt_out",
        KeyType::Bool,
        "Engine",
        "Model improvement opt-out",
        "Exclude request audio from Deepgram's Model Improvement Program.",
    )
    .for_engine("deepgram"),
    spec(
        "deepgram.streaming",
        "deepgram",
        "streaming",
        KeyType::Bool,
        "Engine",
        "Streaming",
        "Stream audio to Deepgram's realtime API while recording; off sends the finished recording instead.",
    )
    .for_engine("deepgram"),
    spec(
        "deepgram.endpointing_ms",
        "deepgram",
        "endpointing_ms",
        KeyType::Int { min: 10, max: 10000 },
        "Engine",
        "Endpointing",
        "Streaming only: milliseconds of silence that end a segment. Unset uses Deepgram's default.",
    )
    .for_engine("deepgram"),
    spec(
        "deepgram.timeout_secs",
        "deepgram",
        "timeout_secs",
        KeyType::Int { min: 1, max: 300 },
        "Engine",
        "Timeout",
        "Seconds to wait for Deepgram: the whole request for a finished recording, the connection and the last transcript when streaming.",
    )
    .for_engine("deepgram"),
    spec(
        "deepgram.endpoint",
        "deepgram",
        "endpoint",
        KeyType::String,
        "Engine",
        "Endpoint",
        "Deepgram /v1/listen endpoint; streaming uses the same URL over wss://. HTTPS is required except for localhost testing.",
    )
    .for_engine("deepgram"),
    spec(
        "whisper.remote_audio_format",
        "whisper",
        "remote_audio_format",
        closed(REMOTE_AUDIO_FORMAT_CHOICES),
        "Engine",
        "Remote audio format",
        "Audio format uploaded to remote endpoints: wav (default) or opus.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.remote_opus_bitrate_kbps",
        "whisper",
        "remote_opus_bitrate_kbps",
        KeyType::Int { min: 6, max: 300 },
        "Engine",
        "Remote Opus bitrate",
        "Ogg Opus upload bitrate in kbps when remote_audio_format = opus (default: 32).",
    )
    .for_engine("whisper"),
    // parakeet
    spec(
        "parakeet.model",
        "parakeet",
        "model",
        KeyType::DynamicEnum { source: "models" },
        "Engine",
        "Model",
        "Parakeet GGUF model name or path to a .gguf file.",
    )
    .for_onnx_engine("parakeet"),
    spec(
        "parakeet.model_type",
        "parakeet",
        "model_type",
        closed(PARAKEET_MODEL_TYPE_CHOICES),
        "Engine",
        "Model type",
        "Force the decoder family instead of auto-detecting it from the model directory.",
    )
    .for_onnx_engine("parakeet")
    // A GGUF file carries its own architecture; the setting is ignored there.
    .onnx_model_only(),
    spec(
        "parakeet.threads",
        "parakeet",
        "threads",
        KeyType::Int { min: 1, max: 256 },
        "Engine",
        "Threads",
        "CPU inference threads for VoxASR. Unset lets the runtime pick; long CPU dictations are fastest at the physical core count.",
    )
    .for_onnx_engine("parakeet"),
    spec(
        "parakeet.gguf_backend",
        "parakeet",
        "gguf_backend",
        closed(&[
            "auto",
            "cpu",
            "cpu_accel",
            "vulkan",
            "hexagon",
            "metal",
            "cuda",
            "rocm",
        ]),
        "Engine",
        "GGUF backend",
        "Compute backend for VoxASR GGUF inference.",
    )
    .for_onnx_engine("parakeet"),
    spec(
        "parakeet.on_demand_loading",
        "parakeet",
        "on_demand_loading",
        KeyType::Bool,
        "Engine",
        "Load model on demand",
        "Load the model when recording starts and unload at idle, trading first-keystroke latency for memory.",
    )
    .for_onnx_engine("parakeet"),
    // moonshine
    spec(
        "moonshine.model",
        "moonshine",
        "model",
        KeyType::DynamicEnum { source: "models" },
        "Engine",
        "Model",
        "Moonshine model name (tiny, base).",
    )
    .for_onnx_engine("moonshine"),
    spec(
        "moonshine.quantized",
        "moonshine",
        "quantized",
        KeyType::Bool,
        "Engine",
        "Quantized model",
        "Legacy 1.x Moonshine setting (retired in 2.0; use Moonshine GGUF checkpoints under [gguf]).",
    )
    .for_onnx_engine("moonshine"),
    spec(
        "moonshine.threads",
        "moonshine",
        "threads",
        KeyType::Int { min: 1, max: 256 },
        "Engine",
        "Threads",
        "Legacy 1.x CPU thread setting (retired in 2.0; use [gguf] threads for Moonshine GGUF models).",
    )
    .for_onnx_engine("moonshine"),
    spec(
        "moonshine.on_demand_loading",
        "moonshine",
        "on_demand_loading",
        KeyType::Bool,
        "Engine",
        "Load model on demand",
        "Load the model when recording starts and unload at idle.",
    )
    .for_onnx_engine("moonshine"),
    // sensevoice
    spec(
        "sensevoice.model",
        "sensevoice",
        "model",
        KeyType::DynamicEnum { source: "models" },
        "Engine",
        "Model",
        "SenseVoice model directory name.",
    )
    .for_onnx_engine("sensevoice"),
    spec(
        "sensevoice.language",
        "sensevoice",
        "language",
        closed(SENSEVOICE_LANG_CHOICES),
        "Engine",
        "Language",
        "SenseVoice language hint, or auto.",
    )
    .for_onnx_engine("sensevoice"),
    spec(
        "sensevoice.use_itn",
        "sensevoice",
        "use_itn",
        KeyType::Bool,
        "Engine",
        "Write numbers as digits",
        "Emit numerals and punctuation rather than spelled-out words.",
    )
    .for_onnx_engine("sensevoice"),
    spec(
        "sensevoice.threads",
        "sensevoice",
        "threads",
        KeyType::Int { min: 1, max: 256 },
        "Engine",
        "Threads",
        "Legacy 1.x CPU thread setting (retired in 2.0; use [gguf] threads for SenseVoice GGUF models).",
    )
    .for_onnx_engine("sensevoice"),
    spec(
        "sensevoice.on_demand_loading",
        "sensevoice",
        "on_demand_loading",
        KeyType::Bool,
        "Engine",
        "Load model on demand",
        "Load the model when recording starts and unload at idle.",
    )
    .for_onnx_engine("sensevoice"),
    // paraformer
    spec(
        "paraformer.model",
        "paraformer",
        "model",
        KeyType::DynamicEnum { source: "models" },
        "Engine",
        "Model",
        "Paraformer model directory name.",
    )
    .for_onnx_engine("paraformer"),
    spec(
        "paraformer.threads",
        "paraformer",
        "threads",
        KeyType::Int { min: 1, max: 256 },
        "Engine",
        "Threads",
        "Legacy 1.x CPU thread setting (retired in 2.0; use [gguf] threads for Paraformer GGUF models).",
    )
    .for_onnx_engine("paraformer"),
    spec(
        "paraformer.on_demand_loading",
        "paraformer",
        "on_demand_loading",
        KeyType::Bool,
        "Engine",
        "Load model on demand",
        "Load the model when recording starts and unload at idle.",
    )
    .for_onnx_engine("paraformer"),
    // dolphin
    spec(
        "dolphin.model",
        "dolphin",
        "model",
        KeyType::DynamicEnum { source: "models" },
        "Engine",
        "Model",
        "Dolphin model directory name.",
    )
    .for_onnx_engine("dolphin"),
    spec(
        "dolphin.threads",
        "dolphin",
        "threads",
        KeyType::Int { min: 1, max: 256 },
        "Engine",
        "Threads",
        "Legacy 1.x CPU thread setting (retired in 2.0; use [gguf] threads for Dolphin GGUF models).",
    )
    .for_onnx_engine("dolphin"),
    spec(
        "dolphin.on_demand_loading",
        "dolphin",
        "on_demand_loading",
        KeyType::Bool,
        "Engine",
        "Load model on demand",
        "Load the model when recording starts and unload at idle.",
    )
    .for_onnx_engine("dolphin"),
    // omnilingual
    spec(
        "omnilingual.model",
        "omnilingual",
        "model",
        KeyType::DynamicEnum { source: "models" },
        "Engine",
        "Model",
        "Omnilingual model directory name.",
    )
    .for_onnx_engine("omnilingual"),
    spec(
        "omnilingual.threads",
        "omnilingual",
        "threads",
        KeyType::Int { min: 1, max: 256 },
        "Engine",
        "Threads",
        "Legacy 1.x CPU thread setting (retired in 2.0; use [gguf] threads for Omnilingual GGUF models).",
    )
    .for_onnx_engine("omnilingual"),
    spec(
        "omnilingual.on_demand_loading",
        "omnilingual",
        "on_demand_loading",
        KeyType::Bool,
        "Engine",
        "Load model on demand",
        "Load the model when recording starts and unload at idle.",
    )
    .for_onnx_engine("omnilingual"),
    // cohere
    spec(
        "cohere.model",
        "cohere",
        "model",
        KeyType::DynamicEnum { source: "models" },
        "Engine",
        "Model",
        "Cohere GGUF model name or path to a .gguf file.",
    )
    .for_onnx_engine("cohere"),
    spec(
        "cohere.language",
        "cohere",
        "language",
        closed(COHERE_LANG_CHOICES),
        "Engine",
        "Language",
        "Cohere Transcribe language code. Use 'auto' with Cohere Transcribe 2.0 / 2.0 Nano, or choose one of the 14 supported languages.",
    )
    .for_onnx_engine("cohere"),
    spec(
        "cohere.transcript_mode",
        "cohere",
        "transcript_mode",
        closed(&["verbatim", "clean"]),
        "Engine",
        "Transcript mode",
        "Cohere Transcribe 2.0 / 2.0 Nano output style: verbatim (default) or clean (drops filler words and repetitions).",
    )
    .for_onnx_engine("cohere"),
    spec(
        "cohere.threads",
        "cohere",
        "threads",
        KeyType::Int { min: 1, max: 256 },
        "Engine",
        "Threads",
        "Inference threads. Unset lets the runtime pick.",
    )
    .for_onnx_engine("cohere"),
    spec(
        "cohere.gguf_backend",
        "cohere",
        "gguf_backend",
        closed(&[
            "auto",
            "cpu",
            "cpu_accel",
            "vulkan",
            "hexagon",
            "metal",
            "cuda",
            "rocm",
        ]),
        "Engine",
        "GGUF backend",
        "Compute backend for VoxASR GGUF inference.",
    )
    .for_onnx_engine("cohere"),
    spec(
        "cohere.max_chunk_secs",
        "cohere",
        "max_chunk_secs",
        KeyType::Int { min: 5, max: 35 },
        "Engine",
        "Max chunk duration",
        "Maximum seconds per Cohere inference; longer recordings split near quiet boundaries.",
    )
    .for_onnx_engine("cohere"),
    spec(
        "cohere.boundary_search_secs",
        "cohere",
        "boundary_search_secs",
        KeyType::Float { min: 0.0, max: 5.0 },
        "Engine",
        "Boundary search",
        "Seconds around each balanced split to search for a quiet boundary.",
    )
    .for_onnx_engine("cohere"),
    spec(
        "cohere.on_demand_loading",
        "cohere",
        "on_demand_loading",
        KeyType::Bool,
        "Engine",
        "Load model on demand",
        "Load the model when recording starts and unload at idle.",
    )
    .for_onnx_engine("cohere"),
    spec(
        "cohere.streaming",
        "cohere",
        "streaming",
        KeyType::Bool,
        "Advanced",
        "Cohere streaming",
        "Type text incrementally while you speak using the shared [streaming] sliding-window engine.",
    )
    .for_onnx_engine("cohere"),
    // shared VoxASR GGUF
    spec(
        "gguf.model",
        "gguf",
        "model",
        KeyType::DynamicEnum { source: "models" },
        "Engine",
        "Model",
        "Name or path of a curated or custom VoxASR GGUF checkpoint.",
    )
    .for_engine("gguf")
    .gated("gguf"),
    spec(
        "gguf.architecture",
        "gguf",
        "architecture",
        KeyType::String,
        "Engine",
        "Architecture",
        "Expected general.architecture value; curated checkpoints validate it automatically.",
    )
    .for_engine("gguf")
    .gated("gguf"),
    spec(
        "gguf.language",
        "gguf",
        "language",
        KeyType::String,
        "Engine",
        "Language",
        "Language hint validated against the selected checkpoint metadata.",
    )
    .for_engine("gguf")
    .gated("gguf"),
    spec(
        "gguf.gguf_backend",
        "gguf",
        "gguf_backend",
        closed(&[
            "auto",
            "cpu",
            "cpu_accel",
            "vulkan",
            "hexagon",
            "metal",
            "cuda",
            "rocm",
        ]),
        "Engine",
        "Runs on",
        "Compute backend for VoxASR GGUF inference.",
    )
    .for_engine("gguf")
    .gated("gguf"),
    spec(
        "gguf.threads",
        "gguf",
        "threads",
        KeyType::Int { min: 1, max: 256 },
        "Engine",
        "Threads",
        "Inference threads. Unset lets VoxASR choose.",
    )
    .for_engine("gguf")
    .gated("gguf"),
    spec(
        "gguf.on_demand_loading",
        "gguf",
        "on_demand_loading",
        KeyType::Bool,
        "Engine",
        "Load model on demand",
        "Load the model when recording starts and unload at idle.",
    )
    .for_engine("gguf")
    .gated("gguf"),
    spec(
        "gguf.streaming",
        "gguf",
        "streaming",
        KeyType::Bool,
        "Engine",
        "Type while speaking",
        "Live streaming transcription (supported for Moonshine Streaming checkpoints; rejected for offline-only GGUF models).",
    )
    .for_engine("gguf")
    .gated("gguf"),
    // tinyasr
    spec(
        "tinyasr.model",
        "tinyasr",
        "model",
        KeyType::DynamicEnum { source: "models" },
        "Engine",
        "Model",
        "TinyASR language pack filename (e.g. en-ru-uk.tzf), pack name (en-ru-uk), or path to a .tzf file.",
    )
    .for_engine("tinyasr"),
    spec(
        "tinyasr.language",
        "tinyasr",
        "language",
        open(WHISPER_LANG_CHOICES),
        "Engine",
        "Language",
        "Language code (e.g. en, sr-Latn), auto to detect with tinylid.bin, or a comma-separated candidate list.",
    )
    .for_engine("tinyasr"),
    spec(
        "tinyasr.initial_prompt",
        "tinyasr",
        "initial_prompt",
        KeyType::String,
        "Engine",
        "Initial prompt",
        "Optional context biasing text (rare words, proper nouns, domain jargon).",
    )
    .for_engine("tinyasr"),
    spec(
        "tinyasr.beam_size",
        "tinyasr",
        "beam_size",
        KeyType::Int { min: 1, max: 32 },
        "Engine",
        "Beam size",
        "Beam width for full-context decoding (1 = greedy, default 4).",
    )
    .for_engine("tinyasr"),
    spec(
        "tinyasr.streaming",
        "tinyasr",
        "streaming",
        KeyType::Bool,
        "Engine",
        "Type while speaking",
        "Enable native live streaming transcription via TinyAsrModel::start_stream.",
    )
    .for_engine("tinyasr"),
    spec(
        "tinyasr.threads",
        "tinyasr",
        "threads",
        KeyType::Int { min: 1, max: 256 },
        "Engine",
        "Threads",
        "CPU inference threads. Unset falls back to [inference] threads, then auto.",
    )
    .for_engine("tinyasr"),
    spec(
        "tinyasr.on_demand_loading",
        "tinyasr",
        "on_demand_loading",
        KeyType::Bool,
        "Engine",
        "Load model on demand",
        "Load the model when recording starts and unload when finished.",
    )
    .for_engine("tinyasr"),
    // openvino
    spec(
        "openvino.model",
        "openvino",
        "model",
        KeyType::DynamicEnum { source: "models" },
        "Engine",
        "Model",
        "OpenVINO Whisper model name or model directory.",
    )
    .for_onnx_engine("openvino"),
    spec(
        "openvino.device",
        "openvino",
        "device",
        closed(OPENVINO_DEVICE_CHOICES),
        "Engine",
        "Device",
        "OpenVINO inference device to try first.",
    )
    .for_onnx_engine("openvino"),
    spec(
        "openvino.quantized",
        "openvino",
        "quantized",
        KeyType::Bool,
        "Engine",
        "Quantized",
        "Prefer int8 quantized model variants.",
    )
    .for_onnx_engine("openvino"),
    spec(
        "openvino.threads",
        "openvino",
        "threads",
        KeyType::Int { min: 1, max: 256 },
        "Engine",
        "Threads",
        "CPU inference threads. Unset lets voxtype pick.",
    )
    .for_onnx_engine("openvino"),
    spec(
        "openvino.language",
        "openvino",
        "language",
        open(WHISPER_LANG_CHOICES),
        "Engine",
        "Language",
        "Whisper language code.",
    )
    .for_onnx_engine("openvino"),
    spec(
        "openvino.translate",
        "openvino",
        "translate",
        KeyType::Bool,
        "Engine",
        "Translate",
        "Translate non-English speech to English.",
    )
    .for_onnx_engine("openvino"),
    spec(
        "openvino.on_demand_loading",
        "openvino",
        "on_demand_loading",
        KeyType::Bool,
        "Engine",
        "Load model on demand",
        "Load the model when recording starts and unload at idle.",
    )
    .for_onnx_engine("openvino"),
    spec(
        "openvino.openvino_dir",
        "openvino",
        "openvino_dir",
        KeyType::String,
        "Engine",
        "Runtime directory",
        "OpenVINO GenAI installation directory containing shared libraries.",
    )
    .for_onnx_engine("openvino"),
    spec(
        "openvino.streaming",
        "openvino",
        "streaming",
        KeyType::Bool,
        "Engine",
        "Streaming",
        "Enable live transcription through the shared sliding-window engine.",
    )
    .for_onnx_engine("openvino"),
    // elevenlabs. There is no `api_key`: the key comes from
    // ELEVENLABS_API_KEY, a key file or a systemd credential, never from
    // config.toml.
    spec(
        "elevenlabs.api_key_file",
        "elevenlabs",
        "api_key_file",
        KeyType::String,
        "Engine",
        "API key file",
        "A file holding the ElevenLabs API key and nothing else. ELEVENLABS_API_KEY or \
         VOXTYPE_ELEVENLABS_API_KEY take precedence. Unset, voxtype also reads a systemd \
         credential and ~/.config/voxtype/keys/elevenlabs. The key never goes in config.toml.",
    )
    .for_engine("elevenlabs"),
    spec(
        "elevenlabs.region",
        "elevenlabs",
        "region",
        closed(&["global", "us", "eu", "india", "singapore"]),
        "Engine",
        "Region",
        "ElevenLabs API endpoint region.",
    )
    .for_engine("elevenlabs"),
    spec(
        "elevenlabs.language_code",
        "elevenlabs",
        "language_code",
        KeyType::String,
        "Engine",
        "Language hint",
        "Optional ISO language hint; empty means automatic detection.",
    )
    .for_engine("elevenlabs"),
    spec(
        "elevenlabs.secondary_language_codes",
        "elevenlabs",
        "secondary_language_codes",
        KeyType::StringList,
        "Engine",
        "Secondary languages",
        "Additional ISO language hints for mixed-language speech (e.g., ru, de).",
    )
    .for_engine("elevenlabs"),
    spec(
        "elevenlabs.mode",
        "elevenlabs",
        "mode",
        closed(&["batch", "realtime", "partials"]),
        "Engine",
        "Mode",
        "Batch upload, committed realtime segments, or revisable live partials.",
    )
    .for_engine("elevenlabs"),
    spec(
        "elevenlabs.model",
        "elevenlabs",
        "model",
        KeyType::String,
        "Engine",
        "Model",
        "ElevenLabs speech-to-text model for batch transcription, such as scribe_v3.",
    )
    .for_engine("elevenlabs"),
    spec(
        "elevenlabs.realtime_model",
        "elevenlabs",
        "realtime_model",
        KeyType::String,
        "Engine",
        "Realtime model",
        "ElevenLabs speech-to-text model for realtime and partials modes, such as scribe_v3_live.",
    )
    .for_engine("elevenlabs"),
    spec(
        "elevenlabs.commit_strategy",
        "elevenlabs",
        "commit_strategy",
        closed(&["vad", "manual"]),
        "Engine",
        "Commit strategy",
        "Commit on provider-detected silence or explicitly when recording stops.",
    )
    .for_engine("elevenlabs"),
    spec(
        "elevenlabs.no_verbatim",
        "elevenlabs",
        "no_verbatim",
        KeyType::Bool,
        "Engine",
        "Remove disfluencies",
        "Ask the provider to remove fillers and disfluencies.",
    )
    .for_engine("elevenlabs"),
    spec(
        "elevenlabs.vad_silence_threshold_secs",
        "elevenlabs",
        "vad_silence_threshold_secs",
        KeyType::Float { min: f32::MIN_POSITIVE as f64, max: f32::MAX as f64 },
        "Engine",
        "VAD silence threshold",
        "Positive finite seconds of silence before the provider commits a segment.",
    )
    .for_engine("elevenlabs"),
    // soniox
    spec(
        "soniox.api_key",
        "soniox",
        "api_key",
        KeyType::String,
        "Engine",
        "API key",
        "Soniox API key. Unset falls back to the SONIOX_API_KEY environment variable.",
    )
    .for_engine("soniox"),
    spec(
        "soniox.region",
        "soniox",
        "region",
        closed(super::SONIOX_REGIONS),
        "Engine",
        "Region",
        "Data-residency region of the Soniox project your API key belongs to. A key only works in its own region.",
    )
    .for_engine("soniox"),
    spec(
        "soniox.model",
        "soniox",
        "model",
        KeyType::String,
        "Engine",
        "Model",
        "Soniox model name. Unset picks stt-rt-v6 for live dictation and stt-async-v6 for the async API and meetings.",
    )
    .for_engine("soniox"),
    spec(
        "soniox.language_hints_strict",
        "soniox",
        "language_hints_strict",
        KeyType::Bool,
        "Engine",
        "Strict language hints",
        "Keep recognition to the hinted languages. Ignored when there are no hints.",
    )
    .for_engine("soniox"),
    spec(
        "soniox.streaming",
        "soniox",
        "streaming",
        KeyType::Bool,
        "Engine",
        "Streaming",
        "Stream over a WebSocket with live partials. Off sends one request when you release the key.",
    )
    .for_engine("soniox"),
    spec(
        "soniox.type_partials",
        "soniox",
        "type_partials",
        KeyType::Bool,
        "Engine",
        "Type partials",
        "Type partial results as they arrive. Off types only finalized segments.",
    )
    .for_engine("soniox"),
    spec(
        "soniox.context",
        "soniox",
        "context",
        KeyType::String,
        "Engine",
        "Context",
        "Short domain description sent to Soniox, e.g. \"medical consultation\".",
    )
    .for_engine("soniox"),
    spec(
        "soniox.terms_file",
        "soniox",
        "terms_file",
        KeyType::String,
        "Engine",
        "Terms file",
        "Path to a JSON list of vocabulary boost terms, loaded at daemon startup.",
    )
    .for_engine("soniox"),
    spec(
        "soniox.async_api",
        "soniox",
        "async_api",
        KeyType::Bool,
        "Engine",
        "Async API",
        "Use Soniox's async file API instead of the real-time one.",
    )
    .for_engine("soniox"),
    spec(
        "soniox.async_max_wait_secs",
        "soniox",
        "async_max_wait_secs",
        KeyType::Int { min: 1, max: 3600 },
        "Engine",
        "Async max wait",
        "Seconds to wait for an async transcription before giving up.",
    )
    .for_engine("soniox"),
    // xai. There is no `api_key`: the key comes from XAI_API_KEY or the
    // file named here, never from config.toml.
    spec(
        "xai.api_key_file",
        "xai",
        "api_key_file",
        KeyType::String,
        "Engine",
        "API key file",
        "A file holding the xAI API key and nothing else. XAI_API_KEY or \
         VOXTYPE_XAI_API_KEY take precedence. Unset, voxtype also reads a systemd \
         credential and ~/.config/voxtype/keys/xai. The key never goes in config.toml.",
    )
    .for_engine("xai"),
    spec(
        "xai.language",
        "xai",
        "language",
        KeyType::String,
        "Engine",
        "Language",
        "ISO 639-1 code such as en or ru. Empty or auto detects the language.",
    )
    .for_engine("xai"),
    spec(
        "xai.format",
        "xai",
        "format",
        KeyType::Bool,
        "Engine",
        "Format numbers and dates",
        "Write numbers, dates and the like the way they are read. Needs a language.",
    )
    .for_engine("xai"),
    spec(
        "xai.timeout_secs",
        "xai",
        "timeout_secs",
        KeyType::Int { min: 5, max: 3600 },
        "Engine",
        "Timeout",
        "Seconds to wait for xAI to transcribe a recording.",
    )
    .for_engine("xai"),
    spec(
        "xai.endpoint",
        "xai",
        "endpoint",
        KeyType::String,
        "Engine",
        "Endpoint",
        "Speech-to-text endpoint. HTTPS is required except on localhost. \
         Empty uses https://api.x.ai/v1/stt.",
    )
    .for_engine("xai"),
    // assemblyai. There is no `api_key`: the key comes from
    // ASSEMBLYAI_API_KEY, a key file or a systemd credential, never from
    // config.toml.
    spec(
        "assemblyai.api_key_file",
        "assemblyai",
        "api_key_file",
        KeyType::String,
        "Engine",
        "API key file",
        "A file holding the AssemblyAI API key and nothing else. ASSEMBLYAI_API_KEY or \
         VOXTYPE_ASSEMBLYAI_API_KEY take precedence. Unset, voxtype also reads a systemd \
         credential and ~/.config/voxtype/keys/assemblyai. The key never goes in config.toml.",
    )
    .for_engine("assemblyai"),
    spec(
        "assemblyai.cleanup",
        "assemblyai",
        "cleanup",
        KeyType::Bool,
        "Engine",
        "Clean up dictation",
        "Type the cleaned-up transcript (filler words and self-corrections removed). \
         Off types the words as spoken.",
    )
    .for_engine("assemblyai"),
    spec(
        "assemblyai.timeout_secs",
        "assemblyai",
        "timeout_secs",
        KeyType::Int { min: 5, max: 3600 },
        "Engine",
        "Timeout",
        "Seconds to wait for AssemblyAI to transcribe a recording. Default 90, as \
         AssemblyAI recommends.",
    )
    .for_engine("assemblyai"),
    spec(
        "assemblyai.language_codes",
        "assemblyai",
        "language_codes",
        KeyType::StringList,
        "Engine",
        "Language codes",
        "Enter a code such as en, or comma-separated codes such as en, es. Use auto or leave it blank to let AssemblyAI choose.",
    )
    .for_engine("assemblyai"),
    spec(
        "assemblyai.stt_prompt",
        "assemblyai",
        "stt_prompt",
        KeyType::String,
        "Engine",
        "Transcription prompt",
        "Context for the transcription, such as the topic or how names are spelled \
         (up to 6000 characters).",
    )
    .for_engine("assemblyai"),
    spec(
        "assemblyai.llm_instruction",
        "assemblyai",
        "llm_instruction",
        KeyType::String,
        "Engine",
        "Cleanup instruction",
        "Replaces AssemblyAI's default cleanup task, e.g. \"Rewrite as a bulleted list\". \
         Unset keeps the default cleanup.",
    )
    .for_engine("assemblyai"),
    spec(
        "assemblyai.rewrite_mode",
        "assemblyai",
        "rewrite_mode",
        closed(super::ASSEMBLYAI_REWRITE_MODES),
        "Engine",
        "Rewrite mode",
        "How the cleanup is done: smart (AssemblyAI's default) or fast.",
    )
    .for_engine("assemblyai"),
    spec(
        "assemblyai.endpoint",
        "assemblyai",
        "endpoint",
        KeyType::String,
        "Engine",
        "Endpoint",
        "Dictation API endpoint. HTTPS is required except on localhost.",
    )
    .for_engine("assemblyai"),
    // voxtype-cloud
    spec(
        "voxtype-cloud.bridge",
        "voxtype-cloud",
        "bridge",
        KeyType::Bool,
        "Engine",
        "Cloud while downloading",
        "While the local model is still downloading, dictate through Voxtype Cloud, then switch to the local model. Each switch is announced.",
    ),
    spec(
        "voxtype-cloud.license_key_file",
        "voxtype-cloud",
        "license_key_file",
        KeyType::String,
        "Engine",
        "License key file",
        "File holding the license key (mode 0600). Unset reads ~/.config/voxtype/keys/voxtype-cloud, where the free tier saves its key.",
    )
    .for_engine("voxtype-cloud"),
    spec(
        "voxtype-cloud.endpoint",
        "voxtype-cloud",
        "endpoint",
        KeyType::String,
        "Engine",
        "Endpoint",
        "Service base URL. HTTPS is required except on localhost.",
    )
    .for_engine("voxtype-cloud"),
    spec(
        "voxtype-cloud.allow_custom_endpoint",
        "voxtype-cloud",
        "allow_custom_endpoint",
        KeyType::Bool,
        "Engine",
        "Allow another endpoint",
        "Send the license key to an endpoint other than https://api.voxtype.io. Only for a server you trust.",
    )
    .for_engine("voxtype-cloud"),
    spec(
        "voxtype-cloud.model",
        "voxtype-cloud",
        "model",
        KeyType::String,
        "Engine",
        "Model",
        "Hosted model to request. The free tier offers whisper-large-v3-turbo (the default) and gigaam-v4 (English and Russian).",
    )
    .for_engine("voxtype-cloud"),
    spec(
        "voxtype-cloud.language",
        "voxtype-cloud",
        "language",
        KeyType::String,
        "Engine",
        "Language",
        "ISO 639-1 code, or auto to detect.",
    )
    .for_engine("voxtype-cloud"),
    spec(
        "voxtype-cloud.upload_format",
        "voxtype-cloud",
        "upload_format",
        closed(&["opus", "wav"]),
        "Engine",
        "Upload format",
        "opus is about a tenth the size and needs ffmpeg (WAV is sent without it).",
    )
    .for_engine("voxtype-cloud"),
    spec(
        "voxtype-cloud.timeout_secs",
        "voxtype-cloud",
        "timeout_secs",
        KeyType::Int { min: 5, max: 600 },
        "Engine",
        "Timeout",
        "Seconds to wait for one request (default 180).",
    )
    .for_engine("voxtype-cloud"),
    // -- Hotkey -------------------------------------------------------------
    spec(
        "hotkey.enabled",
        "hotkey",
        "enabled",
        KeyType::Bool,
        "Hotkey",
        "Built-in listener",
        "Watch the keyboard via evdev. Turn this off when your compositor calls `voxtype record` instead.",
    ),
    spec(
        "hotkey.key",
        "hotkey",
        "key",
        open(HOTKEY_KEY_CHOICES),
        "Hotkey",
        "Hotkey",
        "evdev KEY_* name without the prefix, e.g. SCROLLLOCK or F13.",
    ),
    spec(
        "hotkey.additional_keys",
        "hotkey",
        "additional_keys",
        KeyType::StringList,
        "Hotkey",
        "Additional hotkeys",
        "Extra evdev KEY_* names that trigger the same action as hotkey.key, e.g. RIGHTALT, F13.",
    ),
    spec(
        "hotkey.mode",
        "hotkey",
        "mode",
        closed(HOTKEY_MODE_CHOICES),
        "Hotkey",
        "Hotkey mode",
        "push_to_talk records while the key is held; toggle starts and stops on separate taps.",
    ),
    spec(
        "hotkey.min_hold_ms",
        "hotkey",
        "min_hold_ms",
        KeyType::Int { min: 0, max: 10_000 },
        "Hotkey",
        "Min hold time",
        "Push-to-talk only: releases before this many milliseconds cancel the recording, so short accidental taps produce no text.",
    ),
    spec(
        "hotkey.cancel_key",
        "hotkey",
        "cancel_key",
        open(HOTKEY_CANCEL_CHOICES),
        "Hotkey",
        "Cancel key",
        "Key that aborts an in-flight recording or transcription.",
    ),
    spec(
        "hotkey.paste_last_key",
        "hotkey",
        "paste_last_key",
        open(HOTKEY_PASTE_LAST_CHOICES),
        "Hotkey",
        "Paste last dictation",
        "Key, or modifiers and a key joined with +, that sends your last dictation again. Built-in hotkey detection only, and history must be on.",
    ),
    spec(
        "hotkey.model_modifier",
        "hotkey",
        "model_modifier",
        open(HOTKEY_MODIFIER_CHOICES),
        "Hotkey",
        "Second model key",
        "Hold this alongside the hotkey to transcribe with whisper.secondary_model.",
    ),
    spec(
        "hotkey.double_tap_latch",
        "hotkey",
        "double_tap_latch",
        KeyType::Bool,
        "Hotkey",
        "Double-tap latch",
        "push_to_talk only. Double-tap to keep recording until the next press; a single short tap is discarded.",
    ),
    spec(
        "hotkey.double_tap_max_tap_ms",
        "hotkey",
        "double_tap_max_tap_ms",
        KeyType::Int { min: 50, max: 1000 },
        "Hotkey",
        "Double-tap tap length",
        "Milliseconds. A shorter press counts as a tap for the double-tap latch.",
    ),
    spec(
        "hotkey.double_tap_window_ms",
        "hotkey",
        "double_tap_window_ms",
        KeyType::Int { min: 100, max: 2000 },
        "Hotkey",
        "Double-tap window",
        "Milliseconds after a tap in which a second press latches the recording.",
    ),
    spec(
        "hotkey.cancel_on_other_key",
        "hotkey",
        "cancel_on_other_key",
        KeyType::Bool,
        "Hotkey",
        "Cancel on other key",
        "Cancel the recording when a non-modifier key is pressed while the hotkey is held, so a shortcut like Right Ctrl+C doesn't dictate.",
    ),
    // -- Audio --------------------------------------------------------------
    spec(
        "audio.device",
        "audio",
        "device",
        KeyType::DynamicEnum { source: "devices" },
        "Audio",
        "Microphone",
        "Capture device name, or default to follow the system default.",
    ),
    spec(
        "audio.max_duration_secs",
        "audio",
        "max_duration_secs",
        KeyType::Int { min: 5, max: 3600 },
        "Audio",
        "Longest recording",
        "Safety cap in seconds; recording stops on its own at this point.",
    ),
    spec(
        "audio.keep_failed_recordings",
        "audio",
        "keep_failed_recordings",
        KeyType::Bool,
        "Audio",
        "Keep failed recordings",
        "Save the audio when transcription fails so it can be retried. The 20 most recent are kept, readable only by you.",
    ),
    spec(
        "audio.stop_tail_ms",
        "audio",
        "stop_tail_ms",
        KeyType::Int { min: 0, max: 2000 },
        "Audio",
        "Stop tail",
        "Milliseconds to keep recording after a stop while you're still speaking. 0 stops at once.",
    ),
    spec(
        "audio.pause_media",
        "audio",
        "pause_media",
        KeyType::Bool,
        "Audio",
        "Pause media",
        "Pause MPRIS players when recording starts and resume when it stops.",
    ),
    spec(
        "audio.duck_media",
        "audio",
        "duck_media",
        KeyType::Bool,
        "Audio",
        "Lower media volume",
        "Lower other streams' volume instead of pausing them.",
    ),
    spec(
        "audio.duck_media_volume_percent",
        "audio",
        "duck_media_volume_percent",
        KeyType::Int { min: 0, max: 150 },
        "Audio",
        "Lowered to",
        "Target volume percentage for other streams while ducking.",
    ),
    spec(
        "audio.duck_media_fade_ms",
        "audio",
        "duck_media_fade_ms",
        KeyType::Int { min: 0, max: 5000 },
        "Audio",
        "Fade",
        "Milliseconds to fade media volume down and back up. 0 is instant.",
    ),
    spec(
        "audio.wait_for_device",
        "audio",
        "wait_for_device",
        KeyType::Bool,
        "Audio",
        "Wait for device warm-up",
        "Hold the start cue and OSD until the microphone delivers real audio, up to 1.5 s, so the first word is not lost.",
    ),
    spec(
        "audio.warm_mic_secs",
        "audio",
        "warm_mic_secs",
        KeyType::Int { min: 0, max: 120 },
        "Audio",
        "Warm microphone window",
        "Seconds to keep the microphone stream open after a dictation ends to avoid PipeWire wake-up delay (0 closes it immediately; mic privacy indicator stays lit while warm).",
    ),
    spec(
        "audio.pre_roll_ms",
        "audio",
        "pre_roll_ms",
        KeyType::Int { min: 0, max: 2000 },
        "Audio",
        "Warm pre-roll",
        "Milliseconds of rolling in-memory audio prepended when a take starts on a warm microphone stream.",
    ),
    spec(
        "audio.dead_input.enabled",
        "audio.dead_input",
        "enabled",
        KeyType::Bool,
        "Audio",
        "Stop on a dead microphone",
        "Stop a capture that delivers nothing but exact digital silence.",
    ),
    spec(
        "audio.dead_input.window_ms",
        "audio.dead_input",
        "window_ms",
        KeyType::Int {
            min: 300,
            max: 30_000,
        },
        "Audio",
        "Dead-microphone wait",
        "Milliseconds of all-zero input before the recording is stopped.",
    ),
    spec(
        "audio.dead_input.threshold_dbfs",
        "audio.dead_input",
        "threshold_dbfs",
        KeyType::Float {
            min: -120.0,
            max: 0.0,
        },
        "Audio",
        "Live sound level",
        "Frame level in dBFS that ends the check early as live. It cannot stop a recording.",
    ),
    spec(
        "audio.feedback.enabled",
        "audio.feedback",
        "enabled",
        KeyType::Bool,
        "Audio",
        "Sounds",
        "Play a start and stop sound around each recording.",
    ),
    spec(
        "audio.feedback.theme",
        "audio.feedback",
        "theme",
        open(FEEDBACK_THEME_CHOICES),
        "Audio",
        "Sound theme",
        "Built-in cue set, or a path to a directory of custom .wav files.",
    ),
    spec(
        "audio.feedback.volume",
        "audio.feedback",
        "volume",
        KeyType::Float { min: 0.0, max: 1.0 },
        "Audio",
        "Sound volume",
        "Playback volume for the sound cues, 0.0 to 1.0.",
    ),
    // -- Output -------------------------------------------------------------
    spec(
        "output.mode",
        "output",
        "mode",
        closed(OUTPUT_MODE_CHOICES),
        "Output",
        "Output",
        "type simulates keystrokes, clipboard copies, paste copies then presses the paste keys, file appends to output.file_path.",
    ),
    spec(
        "output.driver_order",
        "output",
        "driver_order",
        KeyType::StringList,
        "Output",
        "Output driver order",
        "Comma-separated typing drivers to try in order (e.g. wtype, dotool, ydotool, clipboard).",
    ),
    spec(
        "output.fallback_to_clipboard",
        "output",
        "fallback_to_clipboard",
        KeyType::Bool,
        "Output",
        "Fall back to clipboard",
        "Copy the text instead of dropping it when every typing driver fails.",
    ),
    spec(
        "output.keep_undelivered_text",
        "output",
        "keep_undelivered_text",
        KeyType::Bool,
        "Output",
        "Keep undelivered text",
        "Save a transcription to a file when no output method can deliver it. The 200 most recent are kept, readable only by you.",
    ),
    spec(
        "output.streaming_commit",
        "output",
        "streaming_commit",
        closed(super::STREAMING_COMMIT_CHOICES),
        "Output",
        "Streaming commit",
        "When a streaming engine's text reaches the output. live types each segment as you speak, without post-processing. on_stop transcribes live but types nothing until you stop, then post-processes and outputs the whole transcript once.",
    ),
    spec(
        "output.streaming_preview_file",
        "output",
        "streaming_preview_file",
        KeyType::String,
        "Output",
        "Streaming preview file",
        "File that shows what a streaming session has heard so far, for an OSD or status bar. auto is $XDG_RUNTIME_DIR/voxtype/live_text. Emptied when the dictation is over.",
    ),
    spec(
        "output.streaming_final_pass",
        "output",
        "streaming_final_pass",
        KeyType::Bool,
        "Output",
        "Streaming final pass",
        "With streaming_commit on_stop, transcribe the whole recording again on stop with the engine's batch mode and output that instead of the streamed text, which is kept if the pass fails.",
    ),
    spec(
        "output.auto_submit",
        "output",
        "auto_submit",
        KeyType::Bool,
        "Output",
        "Press Enter after",
        "Send Return once the transcription has been typed.",
    ),
    spec(
        "output.shift_enter_newlines",
        "output",
        "shift_enter_newlines",
        KeyType::Bool,
        "Output",
        "Line breaks as Shift+Enter",
        "Type embedded newlines as Shift+Enter so chat apps don't submit early.",
    ),
    spec(
        "output.pre_type_delay_ms",
        "output",
        "pre_type_delay_ms",
        KeyType::Int { min: 0, max: 5000 },
        "Output",
        "Delay before typing",
        "Pause in milliseconds before the first keystroke, giving virtual keyboards time to attach.",
    ),
    spec(
        "output.append_text",
        "output",
        "append_text",
        KeyType::String,
        "Output",
        "Add after the text",
        "String added to the end of every transcription, e.g. a trailing space.",
    ),
    spec(
        "output.return_to_start_window",
        "output",
        "return_to_start_window",
        KeyType::Bool,
        "Output",
        "Return to start window",
        "Re-focus the window that was active when recording started before delivering text.",
    ),
    spec(
        "output.focus_restore_delay_ms",
        "output",
        "focus_restore_delay_ms",
        KeyType::Int { min: 0, max: 5000 },
        "Output",
        "Focus restore delay",
        "Pause in milliseconds after re-focusing the start window, before text is delivered.",
    ),
    spec(
        "output.hyprland_require_original_window",
        "output",
        "hyprland_require_original_window",
        KeyType::Bool,
        "Output",
        "Require original Hyprland window for paste",
        "Only send the Hyprland paste shortcut if the window active at recording start is still focused and modifiers are released; otherwise keep the transcript on the clipboard.",
    ),
    spec(
        "output.post_process_enabled",
        "output",
        "post_process_enabled",
        KeyType::Bool,
        "Output",
        "Enable post-processing",
        "Run configured post-processing commands or model cleanup (including profile and meeting post-processing). Turn off to skip post-processing without deleting its settings.",
    ),
    spec(
        "output.post_process.command",
        "output.post_process",
        "command",
        KeyType::String,
        "Output",
        "Post-process command",
        "Shell command that receives the transcription on stdin and returns the cleaned text on stdout.",
    ),
    spec(
        "output.post_process.timeout_ms",
        "output.post_process",
        "timeout_ms",
        KeyType::Int { min: 100, max: 600_000 },
        "Output",
        "Post-process timeout",
        "Milliseconds to wait for the post-process command before typing the original text.",
    ),
    spec(
        "output.post_process.trim",
        "output.post_process",
        "trim",
        KeyType::Bool,
        "Output",
        "Trim post-process output",
        "Strip leading and trailing whitespace from the command's output. Turn off to keep a deliberate trailing space.",
    ),
    spec(
        "output.post_process.fallback_on_empty",
        "output.post_process",
        "fallback_on_empty",
        KeyType::Bool,
        "Output",
        "Keep text when output is empty",
        "Output the original transcription when the command prints nothing. Turn off to let the command drop a transcription.",
    ),
    spec(
        "output.post_process.edit_list",
        "output.post_process",
        "edit_list",
        KeyType::Bool,
        "Output",
        "Require an edit list",
        "Accept only a JSON list of exact, unambiguous edits from the post-process command.",
    ),
    spec(
        "output.post_process.backend",
        "output.post_process",
        "backend",
        closed(POST_PROCESS_BACKEND_CHOICES),
        "Output",
        "Cleanup",
        "Who cleans up each dictation: command (the post-process command), omarchy (the text model Omarchy runs on this machine) or openai (an OpenAI-compatible server). The model backends add roughly 2 to 6 seconds to every dictation; on failure the original text is used.",
    ),
    spec(
        "output.post_process.model",
        "output.post_process",
        "model",
        KeyType::String,
        "Output",
        "Post-process model",
        "Model id for the openai backend, or the Omarchy recipe for the omarchy backend (unset: the last started text model that is running).",
    ),
    spec(
        "output.post_process.url",
        "output.post_process",
        "url",
        KeyType::String,
        "Output",
        "Post-process server URL",
        "Base URL of the server for the openai backend, including /v1.",
    ),
    spec(
        "output.post_process.api_key_file",
        "output.post_process",
        "api_key_file",
        KeyType::String,
        "Output",
        "Post-process key file",
        "A file holding the openai backend's API key. The key never goes in config.toml.",
    ),
    spec(
        "output.post_process.prompt",
        "output.post_process",
        "prompt",
        KeyType::String,
        "Output",
        "Post-process prompt",
        "Instructions for the model backends. Unset uses a built-in prompt that fixes errors and keeps the wording.",
    ),
    spec(
        "output.post_process.reasoning_effort",
        "output.post_process",
        "reasoning_effort",
        KeyType::String,
        "Output",
        "Post-process reasoning effort",
        "Sent to the openai backend as reasoning_effort, e.g. none, minimal or low. Unset sends nothing and the server's default applies; reasoning models think first by default, which slows every dictation.",
    ),
    spec(
        "output.uinput_xkb_layout",
        "output",
        "uinput_xkb_layout",
        KeyType::String,
        "Output",
        "Native keyboard layout",
        "Required for native output: the single XKB layout assigned to the Voxtype virtual keyboard.",
    ),
    spec(
        "output.uinput_xkb_variant",
        "output",
        "uinput_xkb_variant",
        KeyType::String,
        "Output",
        "Native keyboard variant",
        "XKB variant assigned to the Voxtype virtual keyboard; defaults to the base variant.",
    ),
    spec(
        "output.uinput_ready_command",
        "output",
        "uinput_ready_command",
        KeyType::String,
        "Output",
        "Native keyboard readiness hook",
        "Optional command to prepare only the virtual keyboard before each burst; compiled XKB map on stdin, three-second timeout, failure stops output.",
    ),
    // -- Text ---------------------------------------------------------------
    spec(
        "text.lard_disfluency",
        "text",
        "lard_disfluency",
        KeyType::Bool,
        "Text cleanup",
        "LARD disfluency cleanup",
        "Opt in to the local English-only LARD model. Download it first with voxtype setup lard: without the model this stage is skipped and the other cleanup stages still run.",
    ),
    spec(
        "text.lard_model_path",
        "text",
        "lard_model_path",
        KeyType::String,
        "Text cleanup",
        "LARD model",
        "Path to the local disfluency model (VXDF, ELECTRA DCL1, or multilingual DCL2). By default use the model installed by voxtype setup lard in the XDG data directory.",
    ),
    spec(
        "text.language",
        "text",
        "language",
        open(TEXT_LANG_CHOICES),
        "Text cleanup",
        "Dictation language",
        "The language you dictate in (en, en-US, pt-BR), for cleanup that depends on it: LARD is English-only. Set it when a multilingual model detects the language automatically. auto declares nothing. It is not sent to the engine, and an engine language that is set or a single-language model wins over it.",
    ),
    spec(
        "text.punctuation_casing",
        "text",
        "punctuation_casing",
        KeyType::Bool,
        "Text cleanup",
        "Learned punctuation and casing",
        "Add punctuation, sentence boundaries, and letter casing to plain CTC output. Engines that already provide them are unchanged.",
    ),
    spec(
        "text.spoken_punctuation",
        "text",
        "spoken_punctuation",
        KeyType::Bool,
        "Text cleanup",
        "Spoken punctuation",
        "Convert spoken names like \"period\" and \"new line\" into the characters they describe.",
    ),
    spec(
        "text.smart_auto_submit",
        "text",
        "smart_auto_submit",
        KeyType::Bool,
        "Text cleanup",
        "Say \"submit\" to send",
        "Strip a trailing \"submit\" from the transcription and press Return instead.",
    ),
    spec(
        "text.filter_filler_words",
        "text",
        "filter_filler_words",
        KeyType::Bool,
        "Text cleanup",
        "Remove filler words",
        "Remove \"uh\", \"um\" and the rest of text.filler_words from the output.",
    ),
    spec(
        "text.strip_model_punctuation",
        "text",
        "strip_model_punctuation",
        KeyType::Bool,
        "Text cleanup",
        "Drop the model's punctuation",
        "Remove the punctuation the speech model adds, so only spoken punctuation and replacements punctuate the text.",
    ),
    spec(
        "text.collapse_restarts",
        "text",
        "collapse_restarts",
        KeyType::Bool,
        "Text cleanup",
        "Collapse restarts",
        "Remove self-corrections where a phrase is restarted by repeating a word, plus stutters and \"scratch that\" retractions.",
    ),
    spec(
        "text.repair_sentence_breaks",
        "text",
        "repair_sentence_breaks",
        KeyType::Bool,
        "Text cleanup",
        "Repair sentence breaks",
        "Join fragments split off by a premature sentence boundary and add question marks to interrogatives.",
    ),
    spec(
        "text.format_numbers",
        "text",
        "format_numbers",
        KeyType::Bool,
        "Text cleanup",
        "Format numbers",
        "Convert spoken quantities to written form (\"twenty five dollars\" -> \"$25\"). Prose-heavy words like \"one\" and \"first\" are left alone.",
    ),
    spec(
        "text.replacements.<from>",
        REPLACEMENTS_TABLE,
        "<from>",
        KeyType::MapString,
        "Text cleanup",
        "Word replacements",
        "Case-insensitive substitutions applied to the transcription, keyed by the spoken form.",
    ),
    spec(
        "vocabulary.terms",
        "vocabulary",
        "terms",
        KeyType::StringList,
        "Text cleanup",
        "Vocabulary terms",
        "Comma-separated list of custom terms to bias the engine and correct final text.",
    ),
    spec(
        "vocabulary.terms_file",
        "vocabulary",
        "terms_file",
        KeyType::String,
        "Text cleanup",
        "Vocabulary file",
        "Path to a JSON list of terms for every recording, loaded at daemon startup. They bias the engine and correct the final text; a profile's own vocabulary is added after them.",
    ),
    // -- VAD ----------------------------------------------------------------
    spec(
        "vad.enabled",
        "vad",
        "enabled",
        KeyType::Bool,
        "Voice detection",
        "Voice detection",
        "Reject silence-only recordings before they reach the transcriber.",
    ),
    spec(
        "vad.backend",
        "vad",
        "backend",
        closed(VAD_BACKEND_CHOICES),
        "Voice detection",
        "Method",
        "auto picks per engine; energy is RMS-based with no model; whisper uses the bundled Silero model.",
    ),
    spec(
        "vad.threshold",
        "vad",
        "threshold",
        KeyType::Float { min: 0.0, max: 1.0 },
        "Voice detection",
        "Sensitivity",
        "Confidence required to call a recording speech. Higher rejects more.",
    ),
    // -- Meeting ------------------------------------------------------------
    spec(
        "meeting.enabled",
        "meeting",
        "enabled",
        KeyType::Bool,
        "Meeting",
        "Meeting mode",
        "Allow `voxtype meeting` to record and transcribe long sessions.",
    ),
    spec(
        "meeting.offer_enable",
        "meeting",
        "offer_enable",
        KeyType::Bool,
        "Meeting",
        "Offer meeting mode",
        "While meeting mode is off, the tray offers to turn it on. Set false to stop the offer.",
    ),
    spec(
        "meeting.status_notifications",
        "meeting",
        "status_notifications",
        closed(crate::meeting::status_notice::STATUS_MODES),
        "Meeting",
        "Meeting status notifications",
        "Started, paused, resumed and ended notifications. auto skips them while a meeting view is on screen. Errors always notify.",
    ),
    // `meeting start` reads these itself and hands them to the daemon, so
    // the next meeting follows a change without a restart.
    spec(
        "meeting.announce_recording",
        "meeting",
        "announce_recording",
        KeyType::Bool,
        "Meeting",
        "Announce recording",
        "When a meeting starts, play \"This meeting is being recorded and transcribed with Voxtype\" into the call app's microphone so the others hear it, and on your speakers. A courtesy, not consent: recording laws still apply.",
    )
    .live(),
    spec(
        "meeting.my_name",
        "meeting",
        "my_name",
        KeyType::String,
        "Meeting",
        "Your name",
        "Shown instead of \"You\" for your side of a meeting, in the view, exports, summaries and search.",
    ),
    spec(
        "meeting.audio.loopback_device",
        "meeting.audio",
        "loopback_device",
        open(LOOPBACK_CHOICES),
        "Meeting",
        "Loopback capture",
        "Device that captures remote participants. auto detects a monitor source; disabled records only your mic.",
    ),
    spec(
        "meeting.audio.echo_cancel",
        "meeting.audio",
        "echo_cancel",
        closed(ECHO_CANCEL_CHOICES),
        "Meeting",
        "Echo cancellation",
        "auto cancels speaker echo with PipeWire's WebRTC canceller unless the output is headphones, GTCRN otherwise. webrtc forces it, gtcrn is the old behaviour, disabled is neither.",
    ),
    spec(
        "meeting.diarization.enabled",
        "meeting.diarization",
        "enabled",
        KeyType::Bool,
        "Meeting",
        "Speaker diarization",
        "Split the transcript by speaker.",
    ),
    // -- Notifications ------------------------------------------------------
    spec(
        "output.notification.on_recording_start",
        "output.notification",
        "on_recording_start",
        KeyType::Bool,
        "Notifications",
        "When recording starts",
        "Post a desktop notification when recording begins.",
    ),
    spec(
        "output.notification.on_recording_stop",
        "output.notification",
        "on_recording_stop",
        KeyType::Bool,
        "Notifications",
        "When recording stops",
        "Post a desktop notification when recording ends and transcription starts.",
    ),
    spec(
        "output.notification.on_transcription",
        "output.notification",
        "on_transcription",
        KeyType::Bool,
        "Notifications",
        "With the text",
        "Post the transcribed text as a notification when it completes.",
    ),
    spec(
        "output.notification.on_no_speech",
        "output.notification",
        "on_no_speech",
        KeyType::Bool,
        "Notifications",
        "Notify when no speech is heard",
        "Post a notification when voice activity detection finds no speech and the recording is discarded.",
    ),
    spec(
        "output.notification.show_edits",
        "output.notification",
        "show_edits",
        KeyType::Bool,
        "Notifications",
        "Show cleanup edits",
        "When cleanup or post-processing changed the text, show the edits as a word diff in the transcription notification instead of a plain preview.",
    ),
    spec(
        "output.notification.show_engine_icon",
        "output.notification",
        "show_engine_icon",
        KeyType::Bool,
        "Notifications",
        "Engine icon in title",
        "Prefix the notification title with the active engine's icon.",
    ),
    spec(
        "tray.enabled", "tray", "enabled", KeyType::Bool, "Status",
        "Tray icon",
        "Show the Linux system tray icon and recording controls. Enabled by default; restart the daemon after changing. Requires a StatusNotifierItem host, such as Omarchy, KDE, Waybar or GNOME AppIndicator.",
    ),
    spec(
        "omarchy.link_settings_plugin",
        "omarchy",
        "link_settings_plugin",
        KeyType::Bool,
        "Status",
        "Link Omarchy Settings panel",
        "On Omarchy, let the daemon link the packaged Voxtype panel into ~/.config/omarchy/plugins on its first start and refresh it after upgrades. It never replaces your own copy and never re-adds a panel you removed. `voxtype setup omarchy` works either way.",
    ),
    // -- OSD ----------------------------------------------------------------
    spec(
        "osd.enabled",
        "osd",
        "enabled",
        KeyType::Bool,
        "On-screen display",
        "On-screen display",
        "Spawn the floating waveform panel while recording.",
    ),
    spec(
        "osd.frontend",
        "osd",
        "frontend",
        closed(OSD_FRONTEND_CHOICES),
        "On-screen display",
        "Frontend",
        "Which OSD renderer the daemon launches. auto picks quickshell, then gtk4, then native.",
    ),
    spec(
        "osd.style",
        "osd",
        "style",
        KeyType::DynamicEnum { source: "styles" },
        "On-screen display",
        "Style",
        "Quickshell style name, package name, or package path. `voxtype info styles` lists what is installed.",
    ),
    spec(
        "osd.plugin_path",
        "osd",
        "plugin_path",
        KeyType::String,
        "On-screen display",
        "Plugin path",
        "Directory of a Quickshell style package under development. QML in this path is trusted. Unset once the package is installed to a search path.",
    ),
    spec(
        "osd.palette",
        "osd",
        "palette",
        closed(OSD_PALETTE_CHOICES),
        "On-screen display",
        "Palette",
        "Where Quickshell recipes take their colors from. Unset lets the selected package decide.",
    ),
    spec(
        "osd.layout",
        "osd",
        "layout",
        closed(OSD_LAYOUT_CHOICES),
        "On-screen display",
        "Layout",
        "Arrangement preset for the Quickshell OSD host.",
    ),
    spec(
        "osd.card_scale",
        "osd",
        "card_scale",
        KeyType::Float { min: 0.5, max: 4.0 },
        "On-screen display",
        "Card size",
        "Size multiplier for the Quickshell OSD card. 1.0 keeps each layout's built-in size.",
    ),
    spec(
        "osd.position",
        "osd",
        "position",
        closed(OSD_POSITION_CHOICES),
        "On-screen display",
        "Position",
        "Corner or edge of the focused output the panel anchors to.",
    ),
    spec(
        "osd.width_px",
        "osd",
        "width_px",
        KeyType::Int { min: 80, max: 4096 },
        "On-screen display",
        "Width",
        "Panel width in physical pixels.",
    ),
    spec(
        "osd.height_px",
        "osd",
        "height_px",
        KeyType::Int { min: 16, max: 2048 },
        "On-screen display",
        "Height",
        "Panel height in physical pixels.",
    ),
    spec(
        "osd.margin_px",
        "osd",
        "margin_px",
        KeyType::Int { min: 0, max: 512 },
        "On-screen display",
        "Margin",
        "Gap from the screen edge in logical pixels. Corner anchors use it for both axes; centered anchors never sit closer to the top or bottom edge than this.",
    ),
    spec(
        "osd.top_margin",
        "osd",
        "top_margin",
        KeyType::Float { min: 0.0, max: 1.0 },
        "On-screen display",
        "Distance from top",
        "Top edge as a fraction of the focused output's height, matching swayosd. Only used by the centered anchors; top-center mirrors values above 0.5.",
    ),
    spec(
        "osd.opacity",
        "osd",
        "opacity",
        KeyType::Float { min: 0.0, max: 1.0 },
        "On-screen display",
        "Opacity",
        "Opacity of the GTK4 OSD card. It stays the same while the card is shown.",
    ),
    spec(
        "osd.waveform_window_secs",
        "osd",
        "waveform_window_secs",
        KeyType::Float { min: 0.5, max: 30.0 },
        "On-screen display",
        "Waveform length",
        "How many seconds of audio the waveform shows at once.",
    ),
    spec(
        "osd.peak_decay_db_per_sec",
        "osd",
        "peak_decay_db_per_sec",
        KeyType::Float {
            min: 0.0,
            max: 100.0,
        },
        "On-screen display",
        "Peak fall speed",
        "Rate in dB per second at which held peaks fall back.",
    ),
    spec(
        "osd.waveform_gain",
        "osd",
        "waveform_gain",
        KeyType::Float { min: 0.1, max: 50.0 },
        "On-screen display",
        "Waveform gain",
        "Waveform sensitivity on its fixed dB scale. 10 is neutral, each doubling shows input 6 dB louder. Lower for hot mics, raise for quiet ones.",
    ),
    spec(
        "osd.frame.background",
        "osd.frame",
        "background",
        open(OSD_FRAME_BACKGROUND_CHOICES),
        "On-screen display",
        "Frame background",
        "Card background of the Quickshell frame: a palette role name, a literal color like #1e1e2e, or none.",
    ),
    spec(
        "osd.frame.border",
        "osd.frame",
        "border",
        open(OSD_FRAME_BORDER_CHOICES),
        "On-screen display",
        "Frame border",
        "Border of the Quickshell frame: state follows the daemon state color, or use a palette role, a literal color, or none.",
    ),
    spec(
        "osd.frame.glow",
        "osd.frame",
        "glow",
        KeyType::Bool,
        "On-screen display",
        "Frame glow",
        "Voice-reactive soft glow around the Quickshell frame.",
    ),
    spec(
        "osd.frame.halo",
        "osd.frame",
        "halo",
        KeyType::Bool,
        "On-screen display",
        "Frame halo",
        "Extra outline halo the orb layout renders around the frame.",
    ),
    // -- Status -------------------------------------------------------------
    spec(
        "status.icon_theme",
        "status",
        "icon_theme",
        closed(ICON_THEME_CHOICES),
        "Status",
        "Icon theme",
        "Glyph set used by `voxtype status` for Waybar and tray integrations.",
    )
    .live(),
    spec(
        "status.icons.idle",
        "status.icons",
        "idle",
        KeyType::String,
        "Status",
        "Idle icon",
        "Override the theme's idle glyph.",
    )
    .live(),
    spec(
        "status.icons.recording",
        "status.icons",
        "recording",
        KeyType::String,
        "Status",
        "Recording icon",
        "Override the theme's recording glyph.",
    )
    .live(),
    spec(
        "status.icons.transcribing",
        "status.icons",
        "transcribing",
        KeyType::String,
        "Status",
        "Transcribing icon",
        "Override the theme's transcribing glyph.",
    )
    .live(),
    spec(
        "status.icons.streaming",
        "status.icons",
        "streaming",
        KeyType::String,
        "Status",
        "Streaming icon",
        "Override the theme's streaming glyph.",
    )
    .live(),
    spec(
        "status.icons.stopped",
        "status.icons",
        "stopped",
        KeyType::String,
        "Status",
        "Stopped icon",
        "Override the theme's stopped glyph.",
    )
    .live(),
    // -- Advanced -----------------------------------------------------------
    spec(
        "whisper.gpu_isolation",
        "whisper",
        "gpu_isolation",
        KeyType::Bool,
        "Engine",
        "GPU isolation",
        "Transcribe in a child process that exits afterwards, so GPU memory is released between recordings.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.on_demand_loading",
        "whisper",
        "on_demand_loading",
        KeyType::Bool,
        "Engine",
        "Load model on demand",
        "Load the whisper model when recording starts and unload at idle.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.flash_attention",
        "whisper",
        "flash_attention",
        KeyType::Bool,
        "Engine",
        "Flash attention",
        "Enable whisper.cpp's flash-attention kernels. Faster on supported GPUs.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.eager_processing",
        "whisper",
        "eager_processing",
        KeyType::Bool,
        "Advanced",
        "Transcribe while recording (legacy)",
        "Deprecated alias for eager.enabled. Transcribe chunks while you are still speaking to cut perceived latency.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.gpu_device",
        "whisper",
        "gpu_device",
        KeyType::Int { min: 0, max: 15 },
        "Advanced",
        "GPU",
        "Which GPU to run on when more than one is present. Unset uses the first.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.gpu_wait_secs",
        "whisper",
        "gpu_wait_secs",
        KeyType::Int { min: 0, max: 120 },
        "Advanced",
        "GPU wait at startup",
        "Seconds to wait for the graphics driver before loading the model. Only \
         spent when no GPU is present yet; raise it if the daemon starts during \
         login and lands on CPU.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.gpu_required",
        "whisper",
        "gpu_required",
        KeyType::Bool,
        "Advanced",
        "Require a GPU",
        "Fail to load the model instead of falling back to the CPU when no GPU \
         is available.",
    )
    .for_engine("whisper"),
    spec(
        "parakeet.max_window_secs",
        "parakeet",
        "max_window_secs",
        KeyType::Float { min: 0.0, max: 3600.0 },
        "Advanced",
        "Max audio per pass",
        "Longest stretch of audio sent to the model at once (default 60s). \
         Longer recordings are split into overlapping quiet-boundary windows \
         to keep mel normalization, decoder state, and memory stable. 0 disables windowing.",
    )
    .for_engine("parakeet")
    .gated("parakeet"),
    spec(
        "parakeet.window_overlap_secs",
        "parakeet",
        "window_overlap_secs",
        KeyType::Float { min: 0.0, max: 60.0 },
        "Advanced",
        "Window overlap",
        "Audio shared between consecutive windows, used to find where two passes \
         agree so the join is not duplicated or cut short.",
    )
    .for_engine("parakeet")
    .gated("parakeet"),
    spec(
        "parakeet.streaming",
        "parakeet",
        "streaming",
        closed(super::PARAKEET_STREAMING_MODES),
        "Advanced",
        "Streaming transcription",
        "Streaming mode: false (batch), true (auto: native for streaming checkpoints, sliding-window for TDT/Ultra), native, or window (shared [streaming] sliding window).",
    )
    .for_engine("parakeet")
    .gated("parakeet"),
    spec(
        "output.file_path",
        "output",
        "file_path",
        KeyType::String,
        "Output",
        "File",
        "File that file output mode writes transcriptions to. Also the default for --output-file.",
    ),
    spec(
        "output.file_mode",
        "output",
        "file_mode",
        closed(FILE_MODE_CHOICES),
        "Output",
        "File write mode",
        "overwrite replaces the file on each transcription; append adds to it.",
    ),
    spec(
        "output.type_delay_ms",
        "output",
        "type_delay_ms",
        KeyType::Int { min: 0, max: 1000 },
        "Output",
        "Typing delay",
        "Milliseconds between typed characters. 0 types as fast as the driver allows.",
    ),
    spec(
        "output.paste_keys",
        "output",
        "paste_keys",
        open(PASTE_KEY_CHOICES),
        "Output",
        "Paste keystroke",
        "Keystroke paste mode sends after copying. auto (the default) sends ctrl+v to GUI apps and the terminal keystroke to terminals.",
    ),
    spec(
        "output.paste_keys_terminal",
        "output",
        "paste_keys_terminal",
        open(PASTE_KEY_CHOICES),
        "Output",
        "Terminal paste keystroke",
        "Keystroke paste mode sends when the focused window is a terminal (Hyprland, Sway, niri). Default ctrl+shift+v.",
    ),
    spec(
        "output.restore_clipboard",
        "output",
        "restore_clipboard",
        KeyType::Bool,
        "Output",
        "Restore clipboard",
        "Put the previous clipboard contents back after paste mode pastes.",
    ),
    spec(
        "output.restore_clipboard_delay_ms",
        "output",
        "restore_clipboard_delay_ms",
        KeyType::Int { min: 0, max: 10000 },
        "Output",
        "Clipboard restore delay",
        "Milliseconds to wait after the paste keystroke before restoring the clipboard.",
    ),
    spec(
        "output.wait_for_modifier_release",
        "output",
        "wait_for_modifier_release",
        KeyType::Bool,
        "Output",
        "Wait for modifier release",
        "Hold typed output until Ctrl, Alt, Shift and Super are released, so text can't trigger keybindings.",
    ),
    spec(
        "output.modifier_release_timeout_ms",
        "output",
        "modifier_release_timeout_ms",
        KeyType::Int { min: 0, max: 60000 },
        "Output",
        "Modifier release timeout",
        "Milliseconds to wait for held modifiers before falling back to the clipboard.",
    ),
    spec(
        "output.wl_ime_type_timeout_ms",
        "output",
        "wl_ime_type_timeout_ms",
        KeyType::Int {
            min: 100,
            max: 30_000,
        },
        "Output",
        "wl-ime-type timeout",
        "Milliseconds to wait for wl-ime-type to commit each chunk before treating focus as missing.",
    ),
    spec(
        "output.wtype_shift_prefix",
        "output",
        "wtype_shift_prefix",
        KeyType::Bool,
        "Output",
        "wtype Shift prefix",
        "Send a Shift tap before wtype output, for apps that drop the first CJK character.",
    ),
    spec(
        "output.dotool_xkb_layout",
        "output",
        "dotool_xkb_layout",
        KeyType::String,
        "Output",
        "dotool layout",
        "XKB layout for dotool, e.g. de or fr. Needed for non-US layouts.",
    ),
    spec(
        "output.dotool_xkb_variant",
        "output",
        "dotool_xkb_variant",
        KeyType::String,
        "Output",
        "dotool layout variant",
        "XKB layout variant for dotool, e.g. nodeadkeys.",
    ),
    spec(
        "output.eitype_xkb_layout",
        "output",
        "eitype_xkb_layout",
        KeyType::String,
        "Output",
        "eitype layout",
        "XKB layout eitype types with, overriding the system layout while it runs.",
    ),
    spec(
        "output.eitype_xkb_variant",
        "output",
        "eitype_xkb_variant",
        KeyType::String,
        "Output",
        "eitype layout variant",
        "XKB layout variant for eitype, e.g. dvorak or colemak.",
    ),
    spec(
        "output.pre_recording_command",
        "output",
        "pre_recording_command",
        KeyType::String,
        "Output",
        "Pre-recording command",
        "Shell command run when recording starts, e.g. entering a compositor submap.",
    ),
    spec(
        "output.pre_output_command",
        "output",
        "pre_output_command",
        KeyType::String,
        "Output",
        "Pre-output command",
        "Shell command run before text is output.",
    ),
    spec(
        "output.post_output_command",
        "output",
        "post_output_command",
        KeyType::String,
        "Output",
        "Post-output command",
        "Shell command run after output, even if output failed, e.g. resetting a submap.",
    ),
    spec(
        "output.notification.urgency",
        "output.notification",
        "urgency",
        closed(URGENCY_CHOICES),
        "Notifications",
        "Notification urgency",
        "Urgency for voxtype notifications. On GNOME, low skips the popup banner.",
    ),
    spec(
        "state_file",
        "",
        "state_file",
        open(STATE_FILE_CHOICES),
        "Advanced",
        "State file",
        "Where the daemon writes its state for Waybar and record commands: auto, a path, or disabled.",
    ),
    spec(
        "audio.sample_rate",
        "audio",
        "sample_rate",
        KeyType::Int { min: 8000, max: 48000 },
        "Advanced",
        "Sample rate",
        "Capture sample rate in Hz. The engines expect 16000.",
    ),
    spec(
        "audio.external_trigger_silence_timeout_secs",
        "audio",
        "external_trigger_silence_timeout_secs",
        KeyType::Float { min: 0.0, max: 600.0 },
        "Advanced",
        "External-trigger silence timeout",
        "Auto-stop a record start recording after this many seconds of silence. Unset never auto-stops.",
    ),
    spec(
        "audio.external_trigger_speech_threshold_dbfs",
        "audio",
        "external_trigger_speech_threshold_dbfs",
        KeyType::Float { min: -100.0, max: 0.0 },
        "Advanced",
        "External-trigger speech level",
        "Peak level in dBFS that counts as speech for the silence timeout.",
    ),
    spec(
        "audio.external_trigger_stop_command",
        "audio",
        "external_trigger_stop_command",
        KeyType::String,
        "Output",
        "External-trigger stop command",
        "Shell command run whenever a record start recording ends, for any reason.",
    ),
    spec(
        "vad.min_speech_duration_ms",
        "vad",
        "min_speech_duration_ms",
        KeyType::Int { min: 0, max: 10000 },
        "Voice detection",
        "Minimum speech",
        "Recordings with less detected speech than this many milliseconds are discarded.",
    ),
    spec(
        "vad.model",
        "vad",
        "model",
        KeyType::String,
        "Voice detection",
        "VAD model path",
        "Model file for the Whisper VAD backend. Unset uses the default models directory.",
    ),
    spec(
        "vad.streaming_check",
        "vad",
        "streaming_check",
        KeyType::Bool,
        "Voice detection",
        "Incremental Silero VAD",
        "Score Silero VAD incrementally during batch recording so stop-time VAD only finishes the trailing tail.",
    ),
    spec(
        "whisper.eager_chunk_secs",
        "whisper",
        "eager_chunk_secs",
        KeyType::Float { min: 1.0, max: 60.0 },
        "Advanced",
        "Eager chunk length (legacy)",
        "Deprecated alias for eager.chunk_secs. Nominal seconds per chunk when eager processing is on.",
    ),
    spec(
        "whisper.streaming",
        "whisper",
        "streaming",
        KeyType::Bool,
        "Advanced",
        "Whisper streaming",
        "Type text incrementally while you speak using sliding-window re-transcription.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.remote_timeout_secs",
        "whisper",
        "remote_timeout_secs",
        KeyType::Int { min: 1, max: 3600 },
        "Advanced",
        "Remote timeout",
        "Seconds to wait for a remote transcription request.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.remote_send_auto_language",
        "whisper",
        "remote_send_auto_language",
        KeyType::Bool,
        "Advanced",
        "Send language auto",
        "Send an explicit language=auto to remote endpoints that require the field.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.whisper_cli_path",
        "whisper",
        "whisper_cli_path",
        KeyType::String,
        "Advanced",
        "whisper-cli path",
        "whisper-cli binary for the cli backend. Unset searches PATH.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.max_loaded_models",
        "whisper",
        "max_loaded_models",
        KeyType::Int { min: 1, max: 16 },
        "Advanced",
        "Loaded model limit",
        "Models kept in memory at once when gpu_isolation is off.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.cold_model_timeout_secs",
        "whisper",
        "cold_model_timeout_secs",
        KeyType::Int { min: 0, max: 86400 },
        "Advanced",
        "Idle model unload",
        "Seconds before an idle secondary model is unloaded. 0 never unloads.",
    )
    .for_engine("whisper"),
    spec(
        "whisper.context_window_optimization",
        "whisper",
        "context_window_optimization",
        KeyType::Bool,
        "Advanced",
        "Short-clip context window",
        "Use a smaller context window for short recordings, which is faster.",
    )
    .for_engine("whisper"),
    spec(
        "parakeet.streaming_chunk_secs",
        "parakeet",
        "streaming_chunk_secs",
        KeyType::Float { min: 0.0, max: 60.0 },
        "Advanced",
        "Streaming chunk",
        "Seconds per streaming chunk. Smaller is lower latency with more inference overhead.",
    )
    .for_engine("parakeet")
    .gated("parakeet"),
    spec(
        "parakeet.streaming_left_context_secs",
        "parakeet",
        "streaming_left_context_secs",
        KeyType::Float { min: 0.0, max: 60.0 },
        "Advanced",
        "Streaming left context",
        "Seconds of past audio each streaming chunk sees.",
    )
    .for_engine("parakeet")
    .gated("parakeet"),
    spec(
        "parakeet.streaming_right_context_secs",
        "parakeet",
        "streaming_right_context_secs",
        KeyType::Float { min: 0.0, max: 60.0 },
        "Advanced",
        "Streaming right context",
        "Seconds of lookahead each streaming chunk waits for.",
    )
    .for_engine("parakeet")
    .gated("parakeet"),
    spec(
        "parakeet.streaming_max_pause_secs",
        "parakeet",
        "streaming_max_pause_secs",
        KeyType::Float { min: 0.0, max: 60.0 },
        "Advanced",
        "Streaming pause limit",
        "Longest pause the live stream decodes; the rest of a longer pause is left out, so the words after it keep their context. 0 keeps every pause.",
    )
    .for_engine("parakeet")
    .gated("parakeet"),
    spec(
        "streaming.interval_secs",
        "streaming",
        "interval_secs",
        KeyType::Float { min: 0.1, max: 30.0 },
        "Advanced",
        "Streaming interval",
        "Seconds between re-transcriptions of the rolling buffer.",
    ),
    spec(
        "streaming.max_buffer_secs",
        "streaming",
        "max_buffer_secs",
        KeyType::Float { min: 1.0, max: 120.0 },
        "Advanced",
        "Streaming buffer",
        "Buffered seconds before the window slides forward.",
    ),
    spec(
        "streaming.min_speech_rms",
        "streaming",
        "min_speech_rms",
        KeyType::Float { min: 0.0, max: 1.0 },
        "Advanced",
        "Streaming speech floor",
        "Skip re-transcription while the buffer RMS is below this.",
    ),
    spec(
        "streaming.min_audio_secs",
        "streaming",
        "min_audio_secs",
        KeyType::Float { min: 0.0, max: 30.0 },
        "Advanced",
        "Streaming first partial",
        "Buffered seconds before the first partial is attempted.",
    ),
    spec(
        "streaming.partial_min_words",
        "streaming",
        "partial_min_words",
        KeyType::Int { min: 1, max: 100 },
        "Advanced",
        "Streaming words per commit",
        "New stable words needed before a delta is committed.",
    ),
    spec(
        "streaming.type_partials",
        "streaming",
        "type_partials",
        KeyType::Bool,
        "Advanced",
        "Type partials",
        "Type committed deltas live, or only whole segments at the end.",
    ),
    spec(
        "streaming.revision_mode",
        "streaming",
        "revision_mode",
        KeyType::Bool,
        "Advanced",
        "Revision mode",
        "Experimental: type the best guess at once and correct it later with backspace.",
    ),
    spec(
        "streaming.commit_on_pause_secs",
        "streaming",
        "commit_on_pause_secs",
        KeyType::Float { min: 0.0, max: 5.0 },
        "Advanced",
        "Commit on pause",
        "Close the sentence after a pause this long (s) so its text is not revised again. 0 = off.",
    ),
    spec(
        "streaming.sentence_mode",
        "streaming",
        "sentence_mode",
        KeyType::Bool,
        "Advanced",
        "Sentence mode",
        "Type each sentence once, when it is finished, with the same loaded model as ordinary dictation.",
    ),
    spec(
        "streaming.profile",
        "streaming",
        "profile",
        KeyType::String,
        "Advanced",
        "Live profile",
        "Sentence mode only for recordings started with this profile. Unset: every recording.",
    ),
    spec(
        "streaming.sentence_check_secs",
        "streaming",
        "sentence_check_secs",
        KeyType::Float { min: 0.1, max: 1.0 },
        "Advanced",
        "Sentence pause check",
        "Seconds between checks for a pause.",
    ),
    spec(
        "streaming.sentence_pause_secs",
        "streaming",
        "sentence_pause_secs",
        KeyType::Float { min: 0.2, max: 5.0 },
        "Advanced",
        "Sentence pause",
        "A pause this long (s) ends the piece being spoken.",
    ),
    spec(
        "streaming.sentence_short_pause_secs",
        "streaming",
        "sentence_short_pause_secs",
        KeyType::Float { min: 0.0, max: 5.0 },
        "Advanced",
        "Sentence short pause",
        "A pause this long (s) ends a piece that is already long. 0 = off.",
    ),
    spec(
        "streaming.sentence_short_pause_after_secs",
        "streaming",
        "sentence_short_pause_after_secs",
        KeyType::Float { min: 1.0, max: 28.0 },
        "Advanced",
        "Sentence short pause after",
        "How long (s) a piece must be before the short pause ends it.",
    ),
    spec(
        "streaming.sentence_max_secs",
        "streaming",
        "sentence_max_secs",
        KeyType::Float { min: 5.0, max: 28.0 },
        "Advanced",
        "Sentence longest piece",
        "Without a pause, cut at a quiet moment after this long (s).",
    ),
    spec(
        "streaming.sentence_padding_secs",
        "streaming",
        "sentence_padding_secs",
        KeyType::Float { min: 0.0, max: 1.0 },
        "Advanced",
        "Sentence padding",
        "Digital silence (s) put before and after each piece for the model.",
    ),
    spec(
        "streaming.sentence_context_words",
        "streaming",
        "sentence_context_words",
        KeyType::Int { min: 0, max: 150 },
        "Advanced",
        "Sentence context",
        "Words of earlier text given to Whisper with each piece.",
    ),
    spec(
        "streaming.sentence_noise_ratio",
        "streaming",
        "sentence_noise_ratio",
        KeyType::Float { min: 1.0, max: 10.0 },
        "Advanced",
        "Sentence noise ratio",
        "How many times louder than the background speech must be to be heard.",
    ),
    spec(
        "streaming.sentence_period_hold_secs",
        "streaming",
        "sentence_period_hold_secs",
        KeyType::Float { min: 0.0, max: 5.0 },
        "Advanced",
        "Sentence full stop delay",
        "Hold a closing full stop until the next words, or this long a silence (s). 0 types it at once.",
    ),
    spec(
        "streaming.sentence_continuation_words",
        "streaming",
        "sentence_continuation_words",
        KeyType::StringList,
        "Advanced",
        "Continuation words",
        "English words that go on with the sentence before a pause, so its full stop is dropped.",
    ),
    spec(
        "streaming.sentence_conjunctions",
        "streaming",
        "sentence_conjunctions",
        KeyType::StringList,
        "Advanced",
        "Continuation conjunctions",
        "English words that go on with the sentence only after a short gap.",
    ),
    spec(
        "streaming.sentence_conjunction_gap_secs",
        "streaming",
        "sentence_conjunction_gap_secs",
        KeyType::Float { min: 0.0, max: 5.0 },
        "Advanced",
        "Conjunction gap",
        "The longest gap (s) after which a conjunction goes on with the sentence.",
    ),
    spec(
        "streaming.idle_stop_secs",
        "streaming",
        "idle_stop_secs",
        KeyType::Float { min: 0.0, max: 3600.0 },
        "Advanced",
        "Live dictation idle stop",
        "Stop a live dictation after this long (s) without a finished sentence. 0 = never.",
    ),
    spec(
        "streaming.idle_warning_secs",
        "streaming",
        "idle_warning_secs",
        KeyType::Float { min: 0.0, max: 60.0 },
        "Advanced",
        "Idle stop warning",
        "Announce the idle stop this long (s) before it.",
    ),
    spec(
        "streaming_recovery.enabled",
        "streaming_recovery",
        "enabled",
        KeyType::Bool,
        "Advanced",
        "Recover interrupted dictation",
        "Use the configured batch backend to recover audio when any streaming backend ends without text.",
    ),
    spec(
        "streaming_recovery.stop_timeout_secs",
        "streaming_recovery",
        "stop_timeout_secs",
        KeyType::Int { min: 1, max: 120 },
        "Advanced",
        "Streaming stop timeout",
        "Seconds to wait after stopping the microphone before recovering a streaming dictation.",
    ),
    spec(
        "eager.enabled",
        "eager",
        "enabled",
        KeyType::Bool,
        "Advanced",
        "Transcribe while recording",
        "Split audio at quiet boundaries and transcribe chunks while you are still speaking to cut perceived latency across any batch engine.",
    ),
    spec(
        "eager.chunk_secs",
        "eager",
        "chunk_secs",
        KeyType::Float { min: 1.0, max: 60.0 },
        "Advanced",
        "Eager chunk length",
        "Nominal seconds per chunk when eager processing is on; cuts land on the nearest pause.",
    ),
    spec(
        "inference.unload_after_idle_secs",
        "inference",
        "unload_after_idle_secs",
        KeyType::Int { min: 0, max: 86400 },
        "Advanced",
        "Unload idle model after (s)",
        "Unload resident local models after this many seconds of inactivity and lazily reload on the next recording while keeping streaming available. 0 disables automatic unloading.",
    ),
    spec(
        "meeting.chunk_duration_secs",
        "meeting",
        "chunk_duration_secs",
        KeyType::Int { min: 5, max: 600 },
        "Meeting",
        "Chunk length",
        "Seconds of meeting audio per transcription chunk.",
    ),
    spec(
        "meeting.max_duration_mins",
        "meeting",
        "max_duration_mins",
        KeyType::Int { min: 0, max: 1440 },
        "Meeting",
        "Maximum length",
        "Minutes before a meeting stops on its own. 0 is unlimited.",
    ),
    spec(
        "meeting.show_view_on_start",
        "meeting",
        "show_view_on_start",
        KeyType::Bool,
        "Meeting",
        "Show meeting view on start",
        "Open the live meeting view when a meeting starts: the Quickshell view, or the GTK4 window when the meeting view resolves to it.",
    ),
    spec(
        "meeting.view",
        "meeting",
        "view",
        closed(crate::meeting::view::frontend::VIEW_CHOICES),
        "Meeting",
        "Meeting view",
        "Which meeting view opens: auto uses Quickshell, then the GTK4 window; terminal runs `meeting watch` and is never automatic.",
    )
    .live(),
    spec(
        "meeting.calendar.command",
        "meeting.calendar",
        "command",
        KeyType::String,
        "Meeting",
        "Calendar command",
        "Command printing the next meeting as JSON (the Omarchy Next Meeting plugin's format). Empty uses that plugin's command when it is on the bar.",
    ),
    spec(
        "meeting.calendar.window_mins",
        "meeting.calendar",
        "window_mins",
        KeyType::Int { min: 0, max: 120 },
        "Meeting",
        "Calendar window",
        "Minutes either side of a meeting's start within which a calendar event names it.",
    ),
    spec(
        "meeting.calendar.timeout_secs",
        "meeting.calendar",
        "timeout_secs",
        KeyType::Int { min: 1, max: 60 },
        "Meeting",
        "Calendar timeout",
        "Seconds to wait for the calendar command.",
    ),
    spec(
        "meeting.view_opacity",
        "meeting",
        "view_opacity",
        KeyType::Float { min: 0.3, max: 1.0 },
        "Meeting",
        "Meeting view opacity",
        "Background opacity of the meeting view while the pointer is elsewhere. Text stays opaque.",
    ),
    spec(
        "meeting.auto_label_from_title",
        "meeting",
        "auto_label_from_title",
        KeyType::Bool,
        "Meeting",
        "Name speakers from the title",
        "In a two-person meeting titled like \"Pete <> Andrew standup\", name your microphone and every remote voice from the title. Names given by hand are kept.",
    ),
    spec(
        "meeting.speaker_names",
        "meeting",
        "speaker_names",
        closed(crate::meeting::speaker_names::MODES),
        "Meeting",
        "Speaker names from the browser",
        "auto names remote speakers from the voxtype browser extension, which reports who Zoom or Google Meet on the web shows as talking; it does nothing until the extension sends events. off never reads them. Names given by hand are kept.",
    ),
    spec(
        "meeting.speaker_events_path",
        "meeting",
        "speaker_events_path",
        KeyType::String,
        "Meeting",
        "Browser speaker events file",
        "The file the browser extension's native messaging host writes. Empty uses meeting-speakers.ndjson in voxtype's runtime directory.",
    ),
    spec(
        "meeting.retain_audio",
        "meeting",
        "retain_audio",
        KeyType::Bool,
        "Meeting",
        "Keep audio",
        "Keep the meeting's mic, loopback and mixed audio as Opus in its folder.",
    ),
    spec(
        "meeting.announcement_voice",
        "meeting",
        "announcement_voice",
        closed(crate::meeting::announce::VOICES),
        "Meeting",
        "Announcement voice",
        "kokoro is built in and MIT. jessica is an ElevenLabs voice downloaded once on first use, under its own terms: not MIT, redistributable unmodified, no AI training. An announcement audio file overrides both.",
    )
    .live(),
    spec(
        "meeting.announcement_volume",
        "meeting",
        "announcement_volume",
        KeyType::Float { min: 0.0, max: 1.0 },
        "Meeting",
        "Announcement volume",
        "How loud the people on the call hear the announcement, as a linear gain: 1.0 is the clip at full level, 0.5 about 6 dB down, about 0.3 (10 dB down) sounds roughly half as loud, 0.0 is silent. The copy on your own speakers follows your mixer.",
    )
    .live(),
    spec(
        "meeting.announcement_file",
        "meeting",
        "announcement_file",
        KeyType::String,
        "Meeting",
        "Announcement audio",
        "Audio file (WAV, FLAC or Ogg) played instead of the built-in announcement, for your own wording or language. Empty uses the built-in clip.",
    )
    .live(),
    spec(
        "meeting.post_meeting_command",
        "meeting",
        "post_meeting_command",
        KeyType::String,
        "Meeting",
        "Post-meeting command",
        "Shell command run once a meeting's folder is final. Gets VOXTYPE_MEETING_DIR.",
    ),
    spec(
        "meeting.post_meeting_timeout_secs",
        "meeting",
        "post_meeting_timeout_secs",
        KeyType::Int { min: 1, max: 86400 },
        "Meeting",
        "Post-meeting timeout",
        "Seconds before the post-meeting command is killed.",
    ),
    spec(
        "meeting.storage_path",
        "meeting",
        "storage_path",
        open(MEETING_STORAGE_CHOICES),
        "Meeting",
        "Storage path",
        "Where meetings are stored. auto uses ~/.local/share/voxtype/meetings.",
    ),
    spec(
        "meeting.audio.echo_guard",
        "meeting.audio",
        "echo_guard",
        KeyType::Bool,
        "Meeting",
        "Echo guard",
        "Keep the call heard through your speakers out of your lines: drop mic lines that are only its echo, unless the mic level shows you speaking.",
    ),
    spec(
        "meeting.audio.echo_fuzzy_max_words",
        "meeting.audio",
        "echo_fuzzy_max_words",
        KeyType::Int { min: 1, max: 12 },
        "Meeting",
        "Misheard echo length",
        "Longest mic line, in words, checked for misheard echo.",
    ),
    spec(
        "meeting.audio.mic_device",
        "meeting.audio",
        "mic_device",
        KeyType::String,
        "Meeting",
        "Meeting microphone",
        "Microphone for meetings. default uses the [audio] device.",
    ),
    spec(
        "meeting.audio.vad_threshold",
        "meeting.audio",
        "vad_threshold",
        KeyType::Float { min: 0.0, max: 1.0 },
        "Meeting",
        "Chunk speech threshold",
        "RMS below which a meeting chunk is skipped. 0 disables the gate.",
    ),
    spec(
        "meeting.diarization.backend",
        "meeting.diarization",
        "backend",
        closed(DIARIZATION_BACKEND_CHOICES),
        "Meeting",
        "Diarization backend",
        "simple (You/Remote), ml (clusters every voice) or hybrid (You, then Remote 1, Remote 2 by clustering the loopback).",
    ),
    spec(
        "meeting.diarization.max_speakers",
        "meeting.diarization",
        "max_speakers",
        KeyType::Int { min: 1, max: 32 },
        "Meeting",
        "Maximum speakers",
        "Most distinct speakers diarization will label.",
    ),
    spec(
        "meeting.diarization.similarity_threshold",
        "meeting.diarization",
        "similarity_threshold",
        KeyType::Float { min: 0.0, max: 1.0 },
        "Meeting",
        "Speaker similarity",
        "Cosine similarity for the ml backend to call two segments the same speaker.",
    ),
    spec(
        "meeting.diarization.min_segment_ms",
        "meeting.diarization",
        "min_segment_ms",
        KeyType::Int { min: 0, max: 60000 },
        "Meeting",
        "Minimum segment",
        "Shortest segment in milliseconds the ml backend embeds.",
    ),
    spec(
        "meeting.diarization.vad_window_secs",
        "meeting.diarization",
        "vad_window_secs",
        KeyType::Float { min: 0.1, max: 30.0 },
        "Meeting",
        "Diarization window",
        "Sub-window length in seconds fed to the ml embedder.",
    ),
    spec(
        "meeting.diarization.vad_hop_secs",
        "meeting.diarization",
        "vad_hop_secs",
        KeyType::Float { min: 0.05, max: 30.0 },
        "Meeting",
        "Diarization hop",
        "Hop between diarization sub-windows in seconds.",
    ),
    spec(
        "meeting.diarization.vad_rms_floor",
        "meeting.diarization",
        "vad_rms_floor",
        KeyType::Float { min: 0.0, max: 1.0 },
        "Meeting",
        "Diarization silence floor",
        "RMS below which a diarization sub-window counts as silence.",
    ),
    spec(
        "meeting.diarization.model_path",
        "meeting.diarization",
        "model_path",
        KeyType::String,
        "Meeting",
        "Diarization model",
        "Path to the GGUF speaker embedding model for the ml backend. Unset uses the downloaded default.",
    ),
    spec(
        "meeting.summary.backend",
        "meeting.summary",
        "backend",
        closed(SUMMARY_BACKEND_CHOICES),
        "Meeting",
        "Summary backend",
        "Backend for `meeting summarize`: agent (the meeting assistant), local (Ollama), remote (an API), omarchy (the text model Omarchy runs on this machine, which also answers Ask without an agent) or openai (any OpenAI-compatible server). disabled, the default, also uses the assistant.",
    ),
    spec(
        "meeting.summary.ollama_url",
        "meeting.summary",
        "ollama_url",
        KeyType::String,
        "Meeting",
        "Ollama URL",
        "Ollama endpoint for the local summary backend.",
    ),
    spec(
        "meeting.summary.ollama_model",
        "meeting.summary",
        "ollama_model",
        KeyType::String,
        "Meeting",
        "Ollama model",
        "Model the local summary backend asks Ollama for.",
    ),
    spec(
        "meeting.summary.remote_endpoint",
        "meeting.summary",
        "remote_endpoint",
        KeyType::String,
        "Meeting",
        "Remote summary endpoint",
        "API endpoint for the remote summary backend.",
    ),
    spec(
        "meeting.summary.remote_api_key",
        "meeting.summary",
        "remote_api_key",
        KeyType::String,
        "Meeting",
        "Remote summary API key",
        "API key for the remote summary backend.",
    ),
    spec(
        "meeting.summary.omarchy_model",
        "meeting.summary",
        "omarchy_model",
        KeyType::String,
        "Meeting",
        "Omarchy model",
        "Omarchy recipe the omarchy backend uses. Unset uses the last started text model that is running. Voxtype never starts a model.",
    ),
    spec(
        "meeting.summary.openai_url",
        "meeting.summary",
        "openai_url",
        KeyType::String,
        "Meeting",
        "OpenAI-compatible URL",
        "Base URL of the server for the openai backend, including /v1, e.g. http://127.0.0.1:8080/v1. Only a server on this machine answers Ask.",
    ),
    spec(
        "meeting.summary.openai_model",
        "meeting.summary",
        "openai_model",
        KeyType::String,
        "Meeting",
        "OpenAI-compatible model",
        "Model id the openai backend asks for.",
    ),
    spec(
        "meeting.summary.openai_api_key_file",
        "meeting.summary",
        "openai_api_key_file",
        KeyType::String,
        "Meeting",
        "OpenAI-compatible key file",
        "A file holding the openai backend's API key. The key never goes in config.toml.",
    ),
    spec(
        "meeting.actions.remind_in_mins",
        "meeting.actions",
        "remind_in_mins",
        KeyType::Int { min: 1, max: 10080 },
        "Meeting",
        "Reminder delay",
        "Minutes until an Omarchy reminder for an action item goes off, unless a time later today was said.",
    ),
    spec(
        "meeting.actions.todoist_project_id",
        "meeting.actions",
        "todoist_project_id",
        KeyType::String,
        "Meeting",
        "Todoist project",
        "Todoist project ID action items are added to. Empty is the Inbox.",
    ),
    spec(
        "meeting.actions.todoist_token_file",
        "meeting.actions",
        "todoist_token_file",
        KeyType::String,
        "Meeting",
        "Todoist token file",
        "A file holding a Todoist personal API token, instead of connecting in a browser. The token never goes in config.toml.",
    ),
    spec(
        "meeting.share.command",
        "meeting.share",
        "command",
        KeyType::String,
        "Meeting",
        "Share command",
        "Shell command `meeting share --to command` pipes a meeting's notes to, such as a chat webhook or pandoc.",
    ),
    spec(
        "meeting.share.timeout_secs",
        "meeting.share",
        "timeout_secs",
        KeyType::Int { min: 1, max: 3600 },
        "Meeting",
        "Share command timeout",
        "Seconds before the share command is killed.",
    ),
    spec(
        "meeting.share.folder",
        "meeting.share",
        "folder",
        KeyType::String,
        "Meeting",
        "Share folder",
        "Folder `meeting share --to file` saves into. \"auto\" is Documents/Voxtype.",
    ),
    spec(
        "meeting.summary.timeout_secs",
        "meeting.summary",
        "timeout_secs",
        KeyType::Int { min: 1, max: 3600 },
        "Meeting",
        "Summary timeout",
        "Seconds to wait for a summary request.",
    ),
    spec(
        "meeting.detect.enabled",
        "meeting.detect",
        "enabled",
        KeyType::Bool,
        "Meeting",
        "Offer to record calls",
        "Notice a Zoom, Teams or Google Meet call starting and offer to record it. Unset is on for Omarchy, off elsewhere. Needs meeting mode on.",
    ),
    spec(
        "meeting.detect.auto_record_apps",
        "meeting.detect",
        "auto_record_apps",
        KeyType::String,
        "Meeting",
        "Record without asking",
        "Comma-separated call apps (Zoom, Google Meet, Microsoft Teams) whose calls are recorded without a prompt.",
    ),
    spec(
        "meeting.detect.debounce_secs",
        "meeting.detect",
        "debounce_secs",
        KeyType::Int { min: 0, max: 120 },
        "Meeting",
        "Call detection delay",
        "Seconds a call app must hold the mic before the prompt, so a quick mic test does not count.",
    ),
    spec(
        "meeting.detect.on_call_end",
        "meeting.detect",
        "on_call_end",
        closed(super::CALL_END_CHOICES),
        "Meeting",
        "When the call ends",
        "stop ends the recording after the grace period (with Keep recording), ask offers to stop it, keep leaves it running. Only meetings with a detected call.",
    ),
    spec(
        "meeting.detect.stop_grace_secs",
        "meeting.detect",
        "stop_grace_secs",
        KeyType::Int { min: 0, max: 600 },
        "Meeting",
        "Stop grace period",
        "Seconds between \"Call ended\" and the automatic stop, to choose Keep recording.",
    ),
    spec(
        "meeting.summary.auto",
        "meeting.summary",
        "auto",
        KeyType::Bool,
        "Meeting",
        "Summarize at stop",
        "Summarize each meeting when it stops. Unset is on once an agent is allowed.",
    )
    .live(),
    spec(
        "meeting.assistant.local_only",
        "meeting.assistant",
        "local_only",
        KeyType::Bool,
        "Meeting",
        "Local model only",
        "Never send transcripts to an agent; answer and summarize with the local Ollama model.",
    )
    .live(),
    spec(
        "meeting.assistant.agent",
        "meeting.assistant",
        "agent",
        open(ASSISTANT_AGENT_CHOICES),
        "Meeting",
        "Assistant agent",
        "Agent that answers questions and writes summaries. Unset uses the Omarchy default, then PATH.",
    )
    .live(),
    spec(
        "meeting.assistant.timeout_secs",
        "meeting.assistant",
        "timeout_secs",
        KeyType::Int { min: 5, max: 3600 },
        "Meeting",
        "Assistant timeout",
        "Seconds to wait for an answer or a summary.",
    )
    .live(),
    spec(
        "meeting.assistant.max_transcript_chars",
        "meeting.assistant",
        "max_transcript_chars",
        KeyType::Int {
            min: 2_000,
            max: 2_000_000,
        },
        "Meeting",
        "Assistant transcript budget",
        "Transcript characters sent verbatim; longer meetings send a summary of the earlier part.",
    )
    .live(),
    spec(
        "meeting.assistant.open_command",
        "meeting.assistant",
        "open_command",
        KeyType::String,
        "Meeting",
        "Answer Open command",
        "Command the Open action of an ask notification runs. Unset opens the meeting view's Ask tab; empty turns Open off.",
    )
    .live(),
    // -- History --------------------------------------------------------------
    // The daemon re-reads [history] when the file changes, so none of these
    // needs a restart.
    spec(
        "history.enabled",
        "history",
        "enabled",
        KeyType::Bool,
        "History",
        "Dictation history",
        "Keep a record of every dictation, including failed and cancelled ones, in ~/.local/share/voxtype/history/. Search it with `voxtype history search`.",
    )
    .live(),
    spec(
        "history.paused",
        "history",
        "paused",
        KeyType::Bool,
        "History",
        "Pause history",
        "Stop recording dictations until resumed. Nothing dictated while paused is written anywhere.",
    )
    .live(),
    spec(
        "history.retention_days",
        "history",
        "retention_days",
        KeyType::Int { min: 0, max: 36500 },
        "History",
        "Keep history for (days)",
        "Days of history to keep; older days are deleted. 0 keeps history forever.",
    )
    .live(),
    spec(
        "history.exclude_apps",
        "history",
        "exclude_apps",
        KeyType::String,
        "History",
        "Never record in these apps",
        "Comma-separated apps whose dictations are never recorded, matched against the focused window's class. Ships with KeePassXC, Bitwarden, 1Password and Proton Pass. Needs a desktop voxtype can ask for the focused window (Hyprland, Sway, niri).",
    )
    .live(),
    spec(
        "history.record_app",
        "history",
        "record_app",
        KeyType::Bool,
        "History",
        "Record the app",
        "Save which app each dictation went to, such as kitty or firefox.",
    )
    .live(),
    spec(
        "history.record_window_title",
        "history",
        "record_window_title",
        KeyType::Bool,
        "History",
        "Record window titles",
        "Also save the focused window's title. Off by default: titles can hold email subjects, document names and URLs.",
    )
    .live(),
    // -- Local API ------------------------------------------------------------
    // The listener is bound once at daemon start, so every key needs a restart.
    spec(
        "api.enabled",
        "api",
        "enabled",
        KeyType::Bool,
        "Advanced",
        "Local speech-to-text API",
        "Serve an OpenAI-compatible POST /v1/audio/transcriptions from the daemon, using the model it already has loaded. Restart the daemon after changing.",
    ),
    spec(
        "api.host",
        "api",
        "host",
        KeyType::String,
        "Advanced",
        "API address",
        "IP address the API listens on. 127.0.0.1 accepts this machine only; any other address exposes an API with no authentication to the network.",
    ),
    spec(
        "api.port",
        "api",
        "port",
        KeyType::Int { min: 1, max: 65535 },
        "Advanced",
        "API port",
        "TCP port the API listens on.",
    ),
    spec(
        "api.max_upload_mb",
        "api",
        "max_upload_mb",
        KeyType::Int { min: 1, max: 2048 },
        "Advanced",
        "API upload limit (MB)",
        "Largest audio file the API accepts. Larger uploads get HTTP 413.",
    ),
    spec(
        "api.max_audio_secs",
        "api",
        "max_audio_secs",
        KeyType::Int { min: 1, max: 86_400 },
        "Advanced",
        "API audio limit (seconds)",
        "Longest audio the API transcribes. Longer files get HTTP 400.",
    ),
    spec(
        "api.max_queued_requests",
        "api",
        "max_queued_requests",
        KeyType::Int { min: 0, max: 1000 },
        "Advanced",
        "API queue length",
        "Requests that may wait while another API request is transcribing. Requests past this get HTTP 429.",
    ),
    spec(
        "api.api_key_file",
        "api",
        "api_key_file",
        KeyType::String,
        "Advanced",
        "API key file",
        "File holding the bearer key API clients must send. Unset, the key comes from VOXTYPE_LOCAL_API_KEY, the systemd credential voxtype-local-api-key or ~/.config/voxtype/keys/local-api; with none of those the API needs no key.",
    ),
];

// ---------------------------------------------------------------------------
// Profiles
// ---------------------------------------------------------------------------

/// The settable fields of a `[profiles.<name>]` table. `key`, `table` and
/// `section` hold the `<name>` placeholder: the profile names come from the
/// file, so they are listed under the schema's `profiles` object and these
/// fields under `profile_keys`. A running daemon reads them again before
/// each recording, so none needs a restart.
pub const PROFILE_KEYS: &[KeySpec] = &[
    spec(
        "profiles.<name>.engine",
        "profiles.<name>",
        "engine",
        KeyType::DynamicEnum {
            source: "profile_engines",
        },
        "Profiles",
        "Engine",
        "local or cloud for that setup, or one engine. Unset follows the Local/Cloud switch.",
    )
    .live(),
    spec(
        "profiles.<name>.model",
        "profiles.<name>",
        "model",
        KeyType::String,
        "Profiles",
        "Model",
        "Model for this profile's engine. Without an engine, the model picks the engine that owns it.",
    )
    .live(),
    spec(
        "profiles.<name>.language",
        "profiles.<name>",
        "language",
        KeyType::String,
        "Profiles",
        "Language",
        "Language for this profile's engine: en, cs, auto, ...",
    )
    .live(),
    spec(
        "profiles.<name>.streaming",
        "profiles.<name>",
        "streaming",
        KeyType::Bool,
        "Profiles",
        "Streaming",
        "Turn streaming on or off for this profile's engine.",
    )
    .live(),
    spec(
        "profiles.<name>.output_mode",
        "profiles.<name>",
        "output_mode",
        closed(OUTPUT_MODE_CHOICES),
        "Profiles",
        "Output mode",
        "How this profile delivers text. Unset uses output.mode.",
    )
    .live(),
    spec(
        "profiles.<name>.post_process_command",
        "profiles.<name>",
        "post_process_command",
        KeyType::String,
        "Profiles",
        "Post-process command",
        "Command that reshapes this profile's text. Unset uses output.post_process.command.",
    )
    .live(),
    spec(
        "profiles.<name>.post_process_timeout_ms",
        "profiles.<name>",
        "post_process_timeout_ms",
        KeyType::Int {
            min: 1,
            max: 600_000,
        },
        "Profiles",
        "Post-process timeout (ms)",
        "Timeout for this profile's post-process command.",
    )
    .live(),
];

/// Every value a profile's `engine` takes: `local`, `cloud`, each engine,
/// then `remote`.
pub fn profile_engine_choices() -> Vec<&'static str> {
    use strum::IntoEnumIterator;
    super::DictationSource::NAMES
        .iter()
        .copied()
        .chain(super::TranscriptionEngine::iter().map(super::TranscriptionEngine::name))
        .chain(std::iter::once(super::SetupEngine::REMOTE))
        .collect()
}

/// A profile name the CLI writes: letters, digits, `-` and `_`, so the
/// table name never needs quoting.
pub fn valid_profile_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// A key addressing a profile: `profiles.<name>` (the whole table) or
/// `profiles.<name>.<field>`.
#[derive(Debug, Clone)]
pub struct ProfileKey {
    pub name: String,
    pub field: Option<&'static KeySpec>,
}

impl ProfileKey {
    pub fn table(&self) -> String {
        format!("profiles.{}", self.name)
    }

    pub fn dotted_key(&self) -> String {
        match self.field {
            Some(spec) => format!("profiles.{}.{}", self.name, spec.field),
            None => format!("profiles.{}", self.name),
        }
    }
}

/// Parse a profile key. `Err` for a `profiles.` key with an unknown field
/// or a name the CLI does not write; `Ok(None)` for any other key.
pub fn find_profile_key(dotted: &str) -> Result<Option<ProfileKey>, String> {
    let Some(segments) = split_key_path(dotted) else {
        return Ok(None);
    };
    if segments.first().map(String::as_str) != Some("profiles") {
        return Ok(None);
    }
    let (name, field) = match segments.as_slice() {
        [_, name] => (name, None),
        [_, name, field] => (name, Some(field)),
        _ => {
            return Err(format!(
                "'{dotted}' is not a profile key. Use profiles.<name> or profiles.<name>.<field>"
            ))
        }
    };
    if !valid_profile_name(name) {
        return Err(format!(
            "Profile name '{name}' can only hold letters, digits, - and _"
        ));
    }
    let field = match field {
        None => None,
        Some(field) => Some(
            PROFILE_KEYS
                .iter()
                .find(|spec| spec.field == field.as_str())
                .ok_or_else(|| {
                    format!(
                        "Profiles have no '{field}' setting. Settable: {}",
                        PROFILE_KEYS
                            .iter()
                            .map(|spec| spec.field)
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                })?,
        ),
    };
    Ok(Some(ProfileKey {
        name: name.clone(),
        field,
    }))
}

/// The `profile_keys` entries of the schema document.
fn profile_keys_json() -> Json {
    PROFILE_KEYS
        .iter()
        .map(|spec| {
            let mut o = Map::new();
            o.insert("key".into(), json!(spec.key));
            o.insert("field".into(), json!(spec.field));
            o.insert("type".into(), json!(spec.ty.tag()));
            match spec.ty {
                KeyType::Int { min, max } => {
                    o.insert("min".into(), json!(min));
                    o.insert("max".into(), json!(max));
                }
                KeyType::Enum { choices, .. } => {
                    o.insert("choices".into(), json!(choices));
                }
                KeyType::DynamicEnum { source } => {
                    o.insert("source".into(), json!(source));
                    o.insert("choices".into(), json!(profile_engine_choices()));
                }
                _ => {}
            }
            o.insert("section".into(), json!(effective_section(spec)));
            o.insert("label".into(), json!(spec.label));
            o.insert("description".into(), json!(spec.description));
            o.insert("restart_required".into(), json!(spec.restart_required));
            Json::Object(o)
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Lookup
// ---------------------------------------------------------------------------

/// The result of resolving a user-supplied dotted key.
#[derive(Debug, Clone)]
pub enum Found {
    /// A scalar key from [`CONFIG_KEYS`].
    Key(&'static KeySpec),
    /// An entry in a map-valued family: the spec plus the concrete tail
    /// (e.g. `btw` for `text.replacements.btw`).
    MapEntry {
        spec: &'static KeySpec,
        entry: String,
    },
}

impl Found {
    pub fn spec(&self) -> &'static KeySpec {
        match self {
            Found::Key(s) => s,
            Found::MapEntry { spec, .. } => spec,
        }
    }

    /// The `(table, field)` pair to hand to [`ConfigEditor`].
    pub fn target(&self) -> (&str, &str) {
        match self {
            Found::Key(s) => (s.table, s.field),
            Found::MapEntry { spec, entry } => (spec.table, entry.as_str()),
        }
    }

    /// The dotted key as the user would type it. For map entries this is the
    /// concrete path (`text.replacements.btw`), not the spec's placeholder
    /// (`text.replacements.<from>`), so echoed output names something the
    /// user can paste back.
    pub fn dotted_key(&self) -> String {
        match self {
            Found::Key(s) => s.key.to_string(),
            Found::MapEntry { spec, entry } => format!("{}.{}", spec.table, path_segment(entry)),
        }
    }
}

/// Look up a dotted key in the allowlist.
///
/// Exact matches win. Failing that, a key under a [`KeyType::MapString`]
/// family's table (`text.replacements.btw`) resolves to that family with the
/// remaining segment as the entry name.
///
/// Segments may be quoted the way TOML quotes keys, so
/// `text.replacements."vox type"`, `text.replacements.'vox type'` and
/// `text.replacements.vox type` all name the same entry, and a quoted entry
/// may contain dots (`text.replacements."e.g."`). See [`split_key_path`].
pub fn find_key(dotted: &str) -> Option<Found> {
    let segments = split_key_path(dotted)?;
    let matches = |path: &str| path.split('.').eq(segments.iter().map(String::as_str));
    if let Some(s) = CONFIG_KEYS.iter().find(|s| matches(s.key)) {
        // The literal placeholder form ("text.replacements.<from>") is a
        // documentation artifact, not a settable key.
        if matches!(s.ty, KeyType::MapString | KeyType::MapFloat) {
            return None;
        }
        return Some(Found::Key(s));
    }
    let (entry, table) = segments.split_last()?;
    if entry.is_empty() {
        return None;
    }
    CONFIG_KEYS
        .iter()
        .filter(|s| matches!(s.ty, KeyType::MapString | KeyType::MapFloat))
        .find(|s| s.table.split('.').eq(table.iter().map(String::as_str)))
        .and_then(|s| {
            let entry = if s.ty == KeyType::MapFloat {
                let normalized = entry.trim().to_ascii_lowercase();
                if normalized.is_empty() {
                    return None;
                }
                normalized
            } else {
                entry.clone()
            };
            Some(Found::MapEntry { spec: s, entry })
        })
}

/// Split a user-supplied key path into its segments, unquoting TOML-quoted
/// ones (`"..."` with escapes, or literal `'...'`).
///
/// Anything TOML itself parses as a dotted key is read that way. A path it
/// rejects, typically a bare entry with a space like
/// `text.replacements.vox type`, is split on dots as written, which is how
/// every key was read before quoting was supported. A segment there that
/// starts with a quote is a malformed quoted key, not a name, so the path is
/// refused rather than written with literal quote characters.
pub fn split_key_path(dotted: &str) -> Option<Vec<String>> {
    if let Ok(keys) = toml_edit::Key::parse(dotted) {
        return Some(keys.iter().map(|k| k.get().to_string()).collect());
    }
    let segments: Vec<String> = dotted.split('.').map(str::to_string).collect();
    if segments
        .iter()
        .any(|s| s.trim_start().starts_with(['"', '\'']))
    {
        return None;
    }
    Some(segments)
}

/// A key segment as the user can type it back: bare when splitting on dots
/// would recover it, TOML-quoted otherwise.
fn path_segment(segment: &str) -> String {
    if segment.is_empty()
        || segment.contains('.')
        || segment.trim() != segment
        || segment.starts_with(['"', '\''])
    {
        toml_edit::Key::new(segment).display_repr().into_owned()
    } else {
        segment.to_string()
    }
}

/// Where a top-level `[name]` table belongs when voxtype only reads a section
/// of that name nested under another, e.g. `[post_process]` is read as
/// `[output.post_process]`. `None` when `name` is a real top-level section or
/// matches nothing voxtype knows, so unknown sections stay silently ignored.
pub fn misplaced_section_home(name: &str) -> Option<String> {
    let mut homes = std::collections::BTreeSet::new();
    for spec in CONFIG_KEYS {
        let parts: Vec<&str> = spec.key.split('.').collect();
        if parts[0] == name {
            return None;
        }
        // Proper prefixes of two or more segments are the nested tables.
        for depth in 2..parts.len() {
            if parts[depth - 1] == name {
                homes.insert(parts[..depth].join("."));
            }
        }
    }
    (!homes.is_empty()).then(|| {
        homes
            .into_iter()
            .map(|h| format!("[{h}]"))
            .collect::<Vec<_>>()
            .join(" or ")
    })
}

/// Scalar keys only — the ones that appear in the schema's `keys` array.
pub fn scalar_keys() -> impl Iterator<Item = &'static KeySpec> {
    CONFIG_KEYS
        .iter()
        .filter(|s| !matches!(s.ty, KeyType::MapString | KeyType::MapFloat))
}

/// The label every settings surface shows for `key`: `voxtype configure`,
/// `voxtype config schema` and the settings panel. A key missing from the
/// schema shows as itself, and a TUI test catches it.
pub fn label(key: &'static str) -> &'static str {
    CONFIG_KEYS
        .iter()
        .find(|s| s.key == key)
        .map_or(key, |s| s.label)
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

/// A value that passed [`validate_value`] and is ready for [`apply`].
#[derive(Debug, Clone, PartialEq)]
pub enum TypedValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    StringList(Vec<String>),
}

impl TypedValue {
    pub fn to_json(&self) -> Json {
        match self {
            TypedValue::Bool(b) => json!(b),
            TypedValue::Int(n) => json!(n),
            TypedValue::Float(f) => json!(f),
            TypedValue::Str(s) => json!(s),
            TypedValue::StringList(items) => json!(items),
        }
    }

    /// How the value is echoed back in the `Set <key> = <value>` line.
    pub fn display(&self) -> String {
        match self {
            TypedValue::Bool(b) => b.to_string(),
            TypedValue::Int(n) => n.to_string(),
            TypedValue::Float(f) => f.to_string(),
            TypedValue::Str(s) => format!("\"{}\"", s),
            TypedValue::StringList(items) => json!(items).to_string(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ValueError {
    #[error("'{value}' is not a boolean. Use true or false.")]
    NotBool { value: String },
    #[error("'{value}' is not an integer.")]
    NotInt { value: String },
    #[error("'{value}' is not a number.")]
    NotFloat { value: String },
    #[error("{value} is out of range for {key}; expected {min} to {max}.")]
    OutOfRange {
        key: &'static str,
        value: String,
        min: String,
        max: String,
    },
    #[error("'{value}' is not a valid {key}. Valid values: {choices}")]
    NotAChoice {
        key: &'static str,
        value: String,
        choices: String,
    },
    #[error("{key} cannot be set to an empty string. Use `voxtype config unset {key}` instead.")]
    Empty { key: &'static str },
    #[error("{0}")]
    InvalidSetting(String),
}

fn parse_bool(raw: &str) -> Option<bool> {
    match raw.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" | "enabled" => Some(true),
        "false" | "0" | "no" | "off" | "disabled" => Some(false),
        _ => None,
    }
}

/// Type-check and range-check a raw CLI string against a key's spec.
pub fn validate_value(spec: &KeySpec, raw: &str) -> Result<TypedValue, ValueError> {
    match spec.ty {
        KeyType::Bool => parse_bool(raw)
            .map(TypedValue::Bool)
            .ok_or_else(|| ValueError::NotBool {
                value: raw.to_string(),
            }),
        KeyType::Int { min, max } => {
            let n: i64 = raw.trim().parse().map_err(|_| ValueError::NotInt {
                value: raw.to_string(),
            })?;
            if n < min || n > max {
                return Err(ValueError::OutOfRange {
                    key: spec.key,
                    value: n.to_string(),
                    min: min.to_string(),
                    max: max.to_string(),
                });
            }
            Ok(TypedValue::Int(n))
        }
        KeyType::Float { min, max } => {
            let f: f64 = raw.trim().parse().map_err(|_| ValueError::NotFloat {
                value: raw.to_string(),
            })?;
            if !f.is_finite() || f < min || f > max {
                return Err(ValueError::OutOfRange {
                    key: spec.key,
                    value: f.to_string(),
                    min: min.to_string(),
                    max: max.to_string(),
                });
            }
            Ok(TypedValue::Float(f))
        }
        KeyType::Enum { .. } if spec.key == "text.language" => {
            // Stored as the config loader normalizes it, and never anything
            // that is not a language code: the loader would ignore it.
            let value = super::text::normalize_language(raw);
            if value == "auto" || super::text::is_language_tag(&value) {
                Ok(TypedValue::Str(value))
            } else if value.is_empty() {
                Err(ValueError::Empty { key: spec.key })
            } else {
                Err(ValueError::NotAChoice {
                    key: spec.key,
                    value: raw.to_string(),
                    choices: "auto, or a language code such as en, en-US or pt-BR".to_string(),
                })
            }
        }
        KeyType::Enum { choices, open } => {
            if choices.contains(&raw) {
                return Ok(TypedValue::Str(raw.to_string()));
            }
            if let Some(canonical) = choice_alias(spec.key, raw) {
                return Ok(TypedValue::Str(canonical.to_string()));
            }
            if open {
                if raw.is_empty() {
                    return Err(ValueError::Empty { key: spec.key });
                }
                return Ok(TypedValue::Str(raw.to_string()));
            }
            Err(ValueError::NotAChoice {
                key: spec.key,
                value: raw.to_string(),
                choices: choices.join(", "),
            })
        }
        KeyType::StringList => {
            if spec.key == "output.driver_order" {
                let mut drivers = Vec::new();
                for part in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    let parsed = part
                        .parse::<super::OutputDriver>()
                        .map_err(ValueError::InvalidSetting)?;
                    drivers.push(parsed.to_string());
                }
                if drivers.is_empty() {
                    return Err(ValueError::InvalidSetting(
                        "output.driver_order cannot be empty; use `voxtype config unset output.driver_order` to restore the default order".to_string(),
                    ));
                }
                Ok(TypedValue::StringList(drivers))
            } else if spec.key == "hotkey.additional_keys" {
                let trimmed = raw.trim();
                let keys: Vec<String> = if trimmed.starts_with('[') {
                    serde_json::from_str::<Vec<String>>(trimmed)
                        .map_err(|e| {
                            ValueError::InvalidSetting(format!("invalid JSON key list: {e}"))
                        })?
                        .into_iter()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect()
                } else {
                    super::HotkeyConfig::parse_key_list(raw)
                };
                Ok(TypedValue::StringList(keys))
            } else if spec.key == "vocabulary.terms"
                || spec.key == "whisper.remote_keywords"
                || spec.table == "streaming"
            {
                let trimmed = raw.trim();
                let terms: Vec<String> = if trimmed.starts_with('[') {
                    let parsed: Vec<String> = serde_json::from_str(trimmed).map_err(|e| {
                        ValueError::InvalidSetting(format!("invalid JSON term list: {e}"))
                    })?;
                    parsed
                        .into_iter()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect()
                } else {
                    super::parse_remote_keywords(raw)
                };
                Ok(TypedValue::StringList(terms))
            } else {
                let items = super::AssemblyAiConfig::parse_language_codes(raw);
                super::AssemblyAiConfig::check_language_codes(items.iter().map(String::as_str))
                    .map_err(ValueError::InvalidSetting)?;
                Ok(TypedValue::StringList(items))
            }
        }
        KeyType::MapFloat => {
            let parsed: f32 = raw.trim().parse().map_err(|_| ValueError::NotFloat {
                value: raw.to_string(),
            })?;
            let valid = super::validate_language_weight_value(spec.key, parsed)
                .map_err(ValueError::InvalidSetting)?;
            let shortest = valid.to_string().parse::<f64>().unwrap_or(valid as f64);
            Ok(TypedValue::Float(shortest))
        }
        KeyType::String | KeyType::DynamicEnum { .. } | KeyType::MapString => {
            if raw.is_empty() && spec.key != "history.exclude_apps" {
                return Err(ValueError::Empty { key: spec.key });
            }
            if spec.key == "assemblyai.stt_prompt" {
                super::AssemblyAiConfig::check_stt_prompt(Some(raw))
                    .map_err(ValueError::InvalidSetting)?;
            }
            Ok(TypedValue::Str(raw.to_string()))
        }
    }
}

/// Every ONNX engine's config table is `Option` in [`Config`] and its `model`
/// field has no serde default, so a table that exists at all must carry
/// `model`. Writing any *other* key into a table that isn't there yet
/// produces a document the loader rejects — `ConfigEditor::save()` would then
/// roll the whole edit back and the user would see a bare "missing field
/// `model`" for a command that never mentioned models.
///
/// Seed `model` with the engine's default first, which is exactly what the
/// TUI does when it materializes a fresh engine table (see the
/// `*_section_existed` guards in `src/tui/engine.rs`).
fn ensure_required_siblings(editor: &mut ConfigEditor, spec: &KeySpec) {
    let Some(engine) = spec.engine else { return };
    // Whisper's table is not optional and its `model` has a serde default.
    // Cloud engines default `model` in serde; retired ONNX/OpenVINO tables
    // require a `model` string field when materialized.
    let default = crate::model_catalog::default_model(engine);
    if engine == "whisper" || spec.field == "model" {
        return;
    }
    let fallback = if !default.is_empty() {
        default
    } else if matches!(
        engine,
        "moonshine" | "sensevoice" | "paraformer" | "dolphin" | "omnilingual" | "openvino"
    ) {
        ""
    } else {
        return;
    };
    if editor.get_string(spec.table, "model").is_none() {
        editor.set_string(spec.table, "model", fallback);
    }
}

/// Write a validated value into the editor, using the setter that matches the
/// declared type.
///
/// Floats deliberately go through `set_float`, not a formatted `set_string` —
/// writing `volume = "0.70"` is exactly the bug in #451 that made the daemon
/// refuse to load the config it had just written.
pub fn apply(editor: &mut ConfigEditor, found: &Found, value: &TypedValue) {
    ensure_required_siblings(editor, found.spec());
    let (table, field) = found.target();
    if found.spec().key == "parakeet.streaming" {
        if let TypedValue::Str(s) = value {
            match s.as_str() {
                "false" => editor.set_bool(table, field, false),
                "true" => editor.set_bool(table, field, true),
                other => editor.set_string(table, field, other),
            }
            return;
        }
    }
    match value {
        TypedValue::Bool(b) => editor.set_bool(table, field, *b),
        TypedValue::Int(n) => editor.set_int(table, field, *n),
        TypedValue::Float(f) => editor.set_float(table, field, *f),
        TypedValue::Str(s) => editor.set_string(table, field, s),
        TypedValue::StringList(items) => editor.set_string_list(table, field, items),
    }
}

// ---------------------------------------------------------------------------
// Reading resolved values back out of a loaded Config
// ---------------------------------------------------------------------------

fn opt_str(v: Option<&String>) -> Json {
    match v {
        Some(s) => json!(s),
        None => Json::Null,
    }
}

/// Emit an `f32` without the noise its widening to `f64` introduces:
/// `json!(0.6f32)` serializes as 0.6000000238418579. Round-tripping through
/// the shortest decimal that identifies the f32 gives back 0.6, which is what
/// the user typed and what the config file contains.
fn f32_json(v: f32) -> Json {
    match v.to_string().parse::<f64>() {
        Ok(f) => json!(f),
        Err(_) => json!(v),
    }
}

fn language_json(l: &LanguageConfig) -> Json {
    json!(l.as_vec().join(","))
}

/// The effective value of `key` in a fully-resolved [`Config`], as JSON.
///
/// Returns `None` only for keys that aren't in the allowlist. Every
/// [`KeySpec`] must have an arm here; `schema_has_a_resolver_for_every_key`
/// enforces it. Absent optional values resolve to `null`; absent per-engine
/// tables resolve to that engine's compiled-in defaults, since that is what
/// the daemon would use.
pub fn resolve(key: &str, cfg: &Config) -> Option<Json> {
    // Per-engine tables are Option in Config. Fall back to the engine's
    // Default so `value` reflects what the daemon would actually run with.
    let pk = || cfg.parakeet.clone().unwrap_or_default();
    let streaming = || cfg.streaming.clone().unwrap_or_default();
    let mn = || cfg.moonshine.clone().unwrap_or_default();
    let sv = || cfg.sensevoice.clone().unwrap_or_default();
    let pf = || cfg.paraformer.clone().unwrap_or_default();
    let dol = || cfg.dolphin.clone().unwrap_or_default();
    let om = || cfg.omnilingual.clone().unwrap_or_default();
    let co = || cfg.cohere.clone().unwrap_or_default();
    let gg = || cfg.gguf.clone().unwrap_or_default();
    let ta = || cfg.tinyasr.clone().unwrap_or_default();
    let ov = || cfg.openvino.clone().unwrap_or_default();
    let so = || cfg.soniox.clone().unwrap_or_default();
    let dg = || cfg.deepgram.clone().unwrap_or_default();
    let xai = || cfg.xai.clone().unwrap_or_default();
    let aai = || cfg.assemblyai.clone().unwrap_or_default();
    let el = || cfg.elevenlabs.clone().unwrap_or_default();
    let vc = || cfg.voxtype_cloud.clone().unwrap_or_default();
    // Without a table, post-processing is off; report the values a new
    // table would start with.
    let pp = || cfg.output.post_process.clone().unwrap_or_default();

    let v = match key {
        "engine" => json!(cfg.engine.name()),
        "dictation.source" => json!(cfg.dictation_source().name()),
        "dictation.local_engine" => cfg
            .setup_engine(super::DictationSource::Local)
            .map_or(Json::Null, |e| json!(e.name())),
        "dictation.cloud_engine" => cfg
            .setup_engine(super::DictationSource::Cloud)
            .map_or(Json::Null, |e| json!(e.name())),
        "dictation.local_fallback" => json!(cfg.dictation.local_fallback),
        "dictation.fallback_on_empty" => json!(cfg.dictation.fallback_on_empty),

        "whisper.model" => json!(cfg.whisper.model),
        "whisper.secondary_model" => opt_str(cfg.whisper.secondary_model.as_ref()),
        "whisper.mode" => {
            let mode = cfg.whisper.mode.or(cfg.whisper.backend).unwrap_or_default();
            json!(serde_json::to_value(mode).ok()?)
        }
        "whisper.language" => language_json(&cfg.whisper.language),
        "whisper.language_weights.<lang>" => {
            let map: Map<String, Json> = cfg
                .whisper
                .language_weights
                .iter()
                .map(|(k, v)| (k.clone(), f32_json(*v)))
                .collect();
            Json::Object(map)
        }
        "whisper.translate" => json!(cfg.whisper.translate),
        "whisper.threads" => match cfg.whisper.threads {
            Some(n) => json!(n),
            None => Json::Null,
        },
        "whisper.initial_prompt" => opt_str(cfg.whisper.initial_prompt.as_ref()),
        "whisper.remote_endpoint" => opt_str(cfg.whisper.remote_endpoint.as_ref()),
        "whisper.remote_path" => opt_str(cfg.whisper.remote_path.as_ref()),
        "whisper.remote_provider" => opt_str(cfg.whisper.remote_provider.as_ref()),
        "whisper.remote_api_key_file" => opt_str(cfg.whisper.remote_api_key_file.as_ref()),
        "whisper.remote_fallback" => json!(cfg.whisper.remote_fallback),
        "whisper.remote_api_key" => opt_str(cfg.whisper.remote_api_key.as_ref()),
        "whisper.remote_model" => opt_str(cfg.whisper.remote_model.as_ref()),
        "whisper.remote_keywords" => json!(cfg.whisper.remote_keywords),
        "whisper.remote_audio_format" => json!(cfg.whisper.remote_audio_format),
        "whisper.remote_opus_bitrate_kbps" => json!(cfg.whisper.remote_opus_bitrate_kbps),
        "whisper.gpu_isolation" => json!(cfg.whisper.gpu_isolation),
        "whisper.on_demand_loading" => json!(cfg.whisper.on_demand_loading),
        "whisper.flash_attention" => json!(cfg.whisper.flash_attention),
        "whisper.eager_processing" => json!(cfg.whisper.eager_processing),
        "whisper.gpu_device" => match cfg.whisper.gpu_device {
            Some(n) => json!(n),
            None => Json::Null,
        },
        "whisper.gpu_wait_secs" => json!(cfg.whisper.gpu_wait_secs),
        "whisper.gpu_required" => json!(cfg.whisper.gpu_required),

        "deepgram.api_key_file" => opt_str(dg().api_key_file.as_ref()),
        "deepgram.model" => json!(dg().model),
        "deepgram.language" => json!(dg().language),
        "deepgram.smart_format" => json!(dg().smart_format),
        "deepgram.mip_opt_out" => json!(dg().mip_opt_out),
        "deepgram.streaming" => json!(dg().streaming),
        "deepgram.endpointing_ms" => match dg().endpointing_ms {
            Some(ms) => json!(ms),
            None => Json::Null,
        },
        "deepgram.timeout_secs" => json!(dg().timeout_secs),
        "deepgram.endpoint" => json!(dg().endpoint),

        "parakeet.model" => json!(pk().model),
        "parakeet.max_window_secs" => json!(pk().max_window_secs),
        "parakeet.window_overlap_secs" => json!(pk().window_overlap_secs),
        "parakeet.model_type" => match pk().model_type {
            Some(t) => serde_json::to_value(t).ok()?,
            None => Json::Null,
        },
        "parakeet.threads" => match pk().threads {
            Some(n) => json!(n),
            None => Json::Null,
        },
        "parakeet.gguf_backend" => json!(pk().gguf_backend),
        "parakeet.on_demand_loading" => json!(pk().on_demand_loading),
        "parakeet.streaming" => json!(pk().streaming.as_str()),

        "moonshine.model" => json!(mn().model),
        "moonshine.quantized" => json!(mn().quantized),
        "moonshine.threads" => match mn().threads {
            Some(n) => json!(n),
            None => Json::Null,
        },
        "moonshine.on_demand_loading" => json!(mn().on_demand_loading),

        "sensevoice.model" => json!(sv().model),
        "sensevoice.language" => json!(sv().language),
        "sensevoice.use_itn" => json!(sv().use_itn),
        "sensevoice.threads" => match sv().threads {
            Some(n) => json!(n),
            None => Json::Null,
        },
        "sensevoice.on_demand_loading" => json!(sv().on_demand_loading),

        "paraformer.model" => json!(pf().model),
        "paraformer.threads" => match pf().threads {
            Some(n) => json!(n),
            None => Json::Null,
        },
        "paraformer.on_demand_loading" => json!(pf().on_demand_loading),

        "dolphin.model" => json!(dol().model),
        "dolphin.threads" => match dol().threads {
            Some(n) => json!(n),
            None => Json::Null,
        },
        "dolphin.on_demand_loading" => json!(dol().on_demand_loading),

        "omnilingual.model" => json!(om().model),
        "omnilingual.threads" => match om().threads {
            Some(n) => json!(n),
            None => Json::Null,
        },
        "omnilingual.on_demand_loading" => json!(om().on_demand_loading),

        "cohere.model" => json!(co().model),
        "cohere.language" => json!(co().language),
        "cohere.transcript_mode" => json!(co().transcript_mode),
        "cohere.threads" => match co().threads {
            Some(n) => json!(n),
            None => Json::Null,
        },
        "cohere.gguf_backend" => json!(co().gguf_backend),
        "cohere.max_chunk_secs" => json!(co().max_chunk_secs),
        "cohere.boundary_search_secs" => json!(co().boundary_search_secs),
        "cohere.on_demand_loading" => json!(co().on_demand_loading),
        "cohere.streaming" => json!(co().streaming),

        "gguf.model" => json!(gg().model),
        "gguf.architecture" => json!(gg().architecture),
        "gguf.language" => json!(gg().language),
        "gguf.gguf_backend" => json!(gg().gguf_backend),
        "gguf.threads" => match gg().threads {
            Some(n) => json!(n),
            None => Json::Null,
        },
        "gguf.on_demand_loading" => json!(gg().on_demand_loading),
        "gguf.streaming" => json!(gg().streaming),

        "tinyasr.model" => json!(ta().model),
        "tinyasr.language" => language_json(&ta().language),
        "tinyasr.initial_prompt" => opt_str(ta().initial_prompt.as_ref()),
        "tinyasr.beam_size" => json!(ta().beam_size),
        "tinyasr.streaming" => json!(ta().streaming),
        "tinyasr.threads" => match ta().threads {
            Some(n) => json!(n),
            None => Json::Null,
        },
        "tinyasr.on_demand_loading" => json!(ta().on_demand_loading),

        "openvino.model" => json!(ov().model),
        "openvino.device" => json!(ov().device),
        "openvino.quantized" => json!(ov().quantized),
        "openvino.threads" => match ov().threads {
            Some(n) => json!(n),
            None => Json::Null,
        },
        "openvino.language" => json!(ov().language),
        "openvino.translate" => json!(ov().translate),
        "openvino.on_demand_loading" => json!(ov().on_demand_loading),
        "openvino.openvino_dir" => opt_str(ov().openvino_dir.as_ref()),
        "openvino.streaming" => json!(ov().streaming),

        "elevenlabs.api_key_file" => opt_str(el().api_key_file.as_ref()),
        "elevenlabs.region" => json!(el().region),
        "elevenlabs.language_code" => opt_str(el().language_code.as_ref()),
        "elevenlabs.secondary_language_codes" => json!(el().secondary_language_codes),
        "elevenlabs.mode" => json!(el().mode),
        "elevenlabs.model" => json!(el().model),
        "elevenlabs.realtime_model" => json!(el().realtime_model),
        "elevenlabs.commit_strategy" => json!(el().commit_strategy),
        "elevenlabs.no_verbatim" => json!(el().no_verbatim),
        "elevenlabs.vad_silence_threshold_secs" => json!(el().vad_silence_threshold_secs),

        "soniox.api_key" => opt_str(so().api_key.as_ref()),
        "soniox.region" => json!(so().region),
        // Unset resolves per mode, so report the model the daemon would
        // send rather than null.
        "soniox.model" => json!(so().resolved_model()),
        "soniox.language_hints_strict" => json!(so().language_hints_strict),
        "soniox.streaming" => json!(so().streaming),
        "soniox.type_partials" => json!(so().type_partials),
        "soniox.context" => opt_str(so().context.as_ref()),
        "soniox.terms_file" => match so().terms_file {
            Some(p) => json!(p.to_string_lossy()),
            None => Json::Null,
        },
        "soniox.async_api" => json!(so().async_api),
        "soniox.async_max_wait_secs" => json!(so().async_max_wait_secs),
        "voxtype-cloud.bridge" => json!(vc().bridge),
        "voxtype-cloud.license_key_file" => opt_str(vc().license_key_file.as_ref()),
        "voxtype-cloud.endpoint" => json!(vc().endpoint()),
        "voxtype-cloud.allow_custom_endpoint" => json!(vc().allow_custom_endpoint),
        "voxtype-cloud.model" => json!(vc().model),
        "voxtype-cloud.language" => opt_str(vc().language.as_ref()),
        "voxtype-cloud.upload_format" => json!(serde_json::to_value(vc().upload_format).ok()?),
        "voxtype-cloud.timeout_secs" => json!(vc().timeout().as_secs()),

        "xai.api_key_file" => opt_str(xai().api_key_file.as_ref()),
        "xai.language" => opt_str(xai().language.as_ref()),
        "xai.format" => json!(xai().format),
        "xai.timeout_secs" => json!(xai().timeout_secs.unwrap_or(120)),
        "xai.endpoint" => opt_str(xai().endpoint.as_ref()),
        "assemblyai.api_key_file" => opt_str(aai().api_key_file.as_ref()),
        "assemblyai.cleanup" => json!(aai().cleanup),
        "assemblyai.timeout_secs" => json!(aai().timeout_secs),
        "assemblyai.language_codes" => json!(aai().language_codes),
        "assemblyai.stt_prompt" => opt_str(aai().stt_prompt.as_ref()),
        "assemblyai.llm_instruction" => opt_str(aai().llm_instruction.as_ref()),
        "assemblyai.rewrite_mode" => opt_str(aai().rewrite_mode.as_ref()),
        "assemblyai.endpoint" => json!(aai().endpoint),

        "hotkey.enabled" => json!(cfg.hotkey.enabled),
        "hotkey.key" => json!(cfg.hotkey.key),
        "hotkey.additional_keys" => json!(cfg.hotkey.additional_keys),
        "hotkey.mode" => json!(match cfg.hotkey.mode {
            ActivationMode::PushToTalk => "push_to_talk",
            ActivationMode::Toggle => "toggle",
        }),
        "hotkey.min_hold_ms" => json!(cfg.hotkey.min_hold_ms),
        "hotkey.cancel_key" => opt_str(cfg.hotkey.cancel_key.as_ref()),
        "hotkey.paste_last_key" => opt_str(cfg.hotkey.paste_last_key.as_ref()),
        "hotkey.model_modifier" => opt_str(cfg.hotkey.model_modifier.as_ref()),
        "hotkey.double_tap_latch" => json!(cfg.hotkey.double_tap_latch),
        "hotkey.double_tap_max_tap_ms" => json!(cfg.hotkey.double_tap_max_tap_ms),
        "hotkey.double_tap_window_ms" => json!(cfg.hotkey.double_tap_window_ms),
        "hotkey.cancel_on_other_key" => json!(cfg.hotkey.cancel_on_other_key),

        "audio.device" => json!(cfg.audio.device),
        "audio.max_duration_secs" => json!(cfg.audio.max_duration_secs),
        "audio.keep_failed_recordings" => json!(cfg.audio.keep_failed_recordings),
        "audio.stop_tail_ms" => json!(cfg.audio.stop_tail_ms),
        "audio.pause_media" => json!(cfg.audio.pause_media),
        "audio.duck_media" => json!(cfg.audio.duck_media),
        "audio.duck_media_volume_percent" => json!(cfg.audio.duck_media_volume_percent),
        "audio.duck_media_fade_ms" => json!(cfg.audio.duck_media_fade_ms),
        "audio.wait_for_device" => json!(cfg.audio.wait_for_device),
        "audio.warm_mic_secs" => json!(cfg.audio.warm_mic_secs),
        "audio.pre_roll_ms" => json!(cfg.audio.pre_roll_ms),
        "audio.dead_input.enabled" => json!(cfg.audio.dead_input.enabled),
        "audio.dead_input.window_ms" => json!(cfg.audio.dead_input.window_ms),
        "audio.dead_input.threshold_dbfs" => f32_json(cfg.audio.dead_input.threshold_dbfs),
        "audio.feedback.enabled" => json!(cfg.audio.feedback.enabled),
        "audio.feedback.theme" => json!(cfg.audio.feedback.theme),
        "audio.feedback.volume" => f32_json(cfg.audio.feedback.volume),

        "output.mode" => serde_json::to_value(cfg.output.mode.clone()).ok()?,
        "output.driver_order" => match &cfg.output.driver_order {
            Some(list) => json!(list.iter().map(|d| d.to_string()).collect::<Vec<_>>()),
            None => Json::Array(Vec::new()),
        },
        "output.uinput_xkb_layout" => opt_str(cfg.output.uinput_xkb_layout.as_ref()),
        "output.uinput_xkb_variant" => opt_str(cfg.output.uinput_xkb_variant.as_ref()),
        "output.uinput_ready_command" => opt_str(cfg.output.uinput_ready_command.as_ref()),
        "output.fallback_to_clipboard" => json!(cfg.output.fallback_to_clipboard),
        "output.keep_undelivered_text" => json!(cfg.output.keep_undelivered_text),
        "output.streaming_commit" => json!(cfg.output.streaming_commit),
        "output.streaming_preview_file" => opt_str(cfg.output.streaming_preview_file.as_ref()),
        "output.streaming_final_pass" => json!(cfg.output.streaming_final_pass),
        "output.auto_submit" => json!(cfg.output.auto_submit),
        "output.shift_enter_newlines" => json!(cfg.output.shift_enter_newlines),
        "output.pre_type_delay_ms" => json!(cfg.output.pre_type_delay_ms),
        "output.append_text" => opt_str(cfg.output.append_text.as_ref()),
        "output.return_to_start_window" => json!(cfg.output.return_to_start_window),
        "output.focus_restore_delay_ms" => json!(cfg.output.focus_restore_delay_ms),
        "output.hyprland_require_original_window" => {
            json!(cfg.output.hyprland_require_original_window)
        }
        "output.post_process_enabled" => json!(cfg.output.post_process_enabled),
        "output.post_process.command" => match &cfg.output.post_process {
            Some(p) => json!(p.command),
            None => Json::Null,
        },
        "output.post_process.timeout_ms" => json!(pp().timeout_ms),
        "output.post_process.trim" => json!(pp().trim),
        "output.post_process.fallback_on_empty" => json!(pp().fallback_on_empty),
        "output.post_process.edit_list" => json!(pp().edit_list),
        "output.post_process.backend" => json!(pp().backend),
        "output.post_process.model" => opt_str(pp().model.as_ref()),
        "output.post_process.url" => opt_str(pp().url.as_ref()),
        "output.post_process.api_key_file" => opt_str(pp().api_key_file.as_ref()),
        "output.post_process.prompt" => opt_str(pp().prompt.as_ref()),
        "output.post_process.reasoning_effort" => opt_str(pp().reasoning_effort.as_ref()),

        "text.lard_disfluency" => json!(cfg.text.lard_disfluency),
        "text.lard_model_path" => json!(cfg.text.lard_model_path),
        "text.language" => json!(cfg.text.language),
        "text.punctuation_casing" => json!(cfg.text.punctuation_casing),
        "text.spoken_punctuation" => json!(cfg.text.spoken_punctuation),
        "text.smart_auto_submit" => json!(cfg.text.smart_auto_submit),
        "text.filter_filler_words" => json!(cfg.text.filter_filler_words),
        "text.strip_model_punctuation" => json!(cfg.text.strip_model_punctuation),
        "text.collapse_restarts" => json!(cfg.text.collapse_restarts),
        "text.repair_sentence_breaks" => json!(cfg.text.repair_sentence_breaks),
        "text.format_numbers" => json!(cfg.text.format_numbers),
        "text.replacements.<from>" => {
            let map: Map<String, Json> = cfg
                .text
                .replacements
                .iter()
                .map(|(k, v)| (k.clone(), json!(v)))
                .collect();
            Json::Object(map)
        }
        "vocabulary.terms" => json!(cfg.vocabulary.terms),
        "vocabulary.terms_file" => match &cfg.vocabulary.terms_file {
            Some(p) => json!(p.to_string_lossy()),
            None => Json::Null,
        },

        "vad.enabled" => json!(cfg.vad.enabled),
        "vad.backend" => serde_json::to_value(cfg.vad.backend).ok()?,
        "vad.threshold" => f32_json(cfg.vad.threshold),

        "meeting.enabled" => json!(cfg.meeting.enabled),
        "meeting.offer_enable" => json!(cfg.meeting.offer_enable),
        "meeting.status_notifications" => json!(cfg.meeting.status_notifications),
        "meeting.my_name" => opt_str(cfg.meeting.my_name.as_ref()),
        "meeting.audio.loopback_device" => json!(cfg.meeting.audio.loopback_device),
        "meeting.audio.echo_cancel" => json!(cfg.meeting.audio.echo_cancel),
        "meeting.diarization.enabled" => json!(cfg.meeting.diarization.enabled),

        "output.notification.on_recording_start" => {
            json!(cfg.output.notification.on_recording_start)
        }
        "output.notification.on_recording_stop" => {
            json!(cfg.output.notification.on_recording_stop)
        }
        "output.notification.on_transcription" => json!(cfg.output.notification.on_transcription),
        "output.notification.on_no_speech" => json!(cfg.output.notification.on_no_speech),
        "output.notification.show_edits" => json!(cfg.output.notification.show_edits),
        "output.notification.show_engine_icon" => json!(cfg.output.notification.show_engine_icon),

        "tray.enabled" => json!(cfg.tray.enabled),
        "omarchy.link_settings_plugin" => json!(cfg.omarchy.link_settings_plugin),
        "osd.enabled" => json!(cfg.osd.enabled),
        "osd.frontend" => serde_json::to_value(cfg.osd.frontend).ok()?,
        "osd.style" => json!(cfg.osd.style),
        "osd.plugin_path" => match &cfg.osd.plugin_path {
            Some(p) => json!(p.display().to_string()),
            None => Json::Null,
        },
        "osd.palette" => match cfg.osd.palette {
            Some(p) => serde_json::to_value(p).ok()?,
            None => Json::Null,
        },
        "osd.layout" => serde_json::to_value(cfg.osd.layout).ok()?,
        "osd.card_scale" => f32_json(cfg.osd.card_scale),
        "osd.position" => serde_json::to_value(cfg.osd.position).ok()?,
        "osd.width_px" => json!(cfg.osd.width_px),
        "osd.height_px" => json!(cfg.osd.height_px),
        "osd.margin_px" => json!(cfg.osd.margin_px),
        "osd.top_margin" => f32_json(cfg.osd.top_margin),
        "osd.opacity" => f32_json(cfg.osd.opacity),
        "osd.waveform_window_secs" => f32_json(cfg.osd.waveform_window_secs),
        "osd.peak_decay_db_per_sec" => f32_json(cfg.osd.peak_decay_db_per_sec),
        "osd.waveform_gain" => f32_json(cfg.osd.waveform_gain),
        "osd.frame.background" => json!(cfg.osd.frame.background),
        "osd.frame.border" => json!(cfg.osd.frame.border),
        "osd.frame.glow" => json!(cfg.osd.frame.glow),
        "osd.frame.halo" => json!(cfg.osd.frame.halo),

        "status.icon_theme" => json!(cfg.status.icon_theme),
        "status.icons.idle" => opt_str(cfg.status.icons.idle.as_ref()),
        "status.icons.recording" => opt_str(cfg.status.icons.recording.as_ref()),
        "status.icons.transcribing" => opt_str(cfg.status.icons.transcribing.as_ref()),
        "status.icons.streaming" => opt_str(cfg.status.icons.streaming.as_ref()),
        "status.icons.stopped" => opt_str(cfg.status.icons.stopped.as_ref()),

        "output.file_path" => cfg
            .output
            .file_path
            .as_ref()
            .map(|p| json!(p.display().to_string()))
            .unwrap_or(Json::Null),
        "output.file_mode" => json!(cfg.output.file_mode),
        "output.type_delay_ms" => json!(cfg.output.type_delay_ms),
        "output.paste_keys" => opt_str(cfg.output.paste_keys.as_ref()),
        "output.paste_keys_terminal" => opt_str(cfg.output.paste_keys_terminal.as_ref()),
        "output.restore_clipboard" => json!(cfg.output.restore_clipboard),
        "output.restore_clipboard_delay_ms" => json!(cfg.output.restore_clipboard_delay_ms),
        "output.wait_for_modifier_release" => json!(cfg.output.wait_for_modifier_release),
        "output.modifier_release_timeout_ms" => json!(cfg.output.modifier_release_timeout_ms),
        "output.wl_ime_type_timeout_ms" => json!(cfg.output.wl_ime_type_timeout_ms),
        "output.wtype_shift_prefix" => json!(cfg.output.wtype_shift_prefix),
        "output.dotool_xkb_layout" => opt_str(cfg.output.dotool_xkb_layout.as_ref()),
        "output.dotool_xkb_variant" => opt_str(cfg.output.dotool_xkb_variant.as_ref()),
        "output.eitype_xkb_layout" => opt_str(cfg.output.eitype_xkb_layout.as_ref()),
        "output.eitype_xkb_variant" => opt_str(cfg.output.eitype_xkb_variant.as_ref()),
        "output.pre_recording_command" => opt_str(cfg.output.pre_recording_command.as_ref()),
        "output.pre_output_command" => opt_str(cfg.output.pre_output_command.as_ref()),
        "output.post_output_command" => opt_str(cfg.output.post_output_command.as_ref()),
        "output.notification.urgency" => json!(cfg.output.notification.urgency),
        "state_file" => opt_str(cfg.state_file.as_ref()),
        "audio.sample_rate" => json!(cfg.audio.sample_rate),
        "audio.external_trigger_silence_timeout_secs" => {
            json!(cfg.audio.external_trigger_silence_timeout_secs)
        }
        "audio.external_trigger_speech_threshold_dbfs" => {
            json!(cfg.audio.external_trigger_speech_threshold_dbfs)
        }
        "audio.external_trigger_stop_command" => {
            opt_str(cfg.audio.external_trigger_stop_command.as_ref())
        }
        "vad.min_speech_duration_ms" => json!(cfg.vad.min_speech_duration_ms),
        "vad.model" => opt_str(cfg.vad.model.as_ref()),
        "vad.streaming_check" => json!(cfg.vad.streaming_check),
        "whisper.eager_chunk_secs" => json!(cfg.whisper.eager_chunk_secs),
        "whisper.streaming" => json!(cfg.whisper.streaming),
        "whisper.remote_timeout_secs" => json!(cfg.whisper.remote_timeout_secs),
        "whisper.remote_send_auto_language" => json!(cfg.whisper.remote_send_auto_language),
        "whisper.whisper_cli_path" => opt_str(cfg.whisper.whisper_cli_path.as_ref()),
        "whisper.max_loaded_models" => json!(cfg.whisper.max_loaded_models),
        "whisper.cold_model_timeout_secs" => json!(cfg.whisper.cold_model_timeout_secs),
        "whisper.context_window_optimization" => json!(cfg.whisper.context_window_optimization),
        "parakeet.streaming_chunk_secs" => json!(pk().streaming_chunk_secs),
        "parakeet.streaming_left_context_secs" => json!(pk().streaming_left_context_secs),
        "parakeet.streaming_right_context_secs" => json!(pk().streaming_right_context_secs),
        "parakeet.streaming_max_pause_secs" => f32_json(pk().streaming_max_pause_secs),
        "streaming.interval_secs" => json!(streaming().interval_secs),
        "streaming.max_buffer_secs" => json!(streaming().max_buffer_secs),
        "streaming.min_speech_rms" => json!(streaming().min_speech_rms),
        "streaming.min_audio_secs" => json!(streaming().min_audio_secs),
        "streaming.partial_min_words" => {
            json!(streaming().partial_min_words)
        }
        "streaming.type_partials" => json!(streaming().type_partials),
        "streaming.revision_mode" => json!(streaming().revision_mode),
        "streaming.commit_on_pause_secs" => f32_json(streaming().commit_on_pause_secs),
        "streaming.sentence_mode" => json!(streaming().sentence_mode),
        "streaming.profile" => opt_str(streaming().profile.as_ref()),
        "streaming.sentence_check_secs" => f32_json(streaming().sentence_check_secs),
        "streaming.sentence_pause_secs" => f32_json(streaming().sentence_pause_secs),
        "streaming.sentence_short_pause_secs" => f32_json(streaming().sentence_short_pause_secs),
        "streaming.sentence_short_pause_after_secs" => {
            f32_json(streaming().sentence_short_pause_after_secs)
        }
        "streaming.sentence_max_secs" => f32_json(streaming().sentence_max_secs),
        "streaming.sentence_padding_secs" => f32_json(streaming().sentence_padding_secs),
        "streaming.sentence_context_words" => json!(streaming().sentence_context_words),
        "streaming.sentence_noise_ratio" => f32_json(streaming().sentence_noise_ratio),
        "streaming.sentence_period_hold_secs" => f32_json(streaming().sentence_period_hold_secs),
        "streaming.sentence_continuation_words" => json!(streaming().sentence_continuation_words),
        "streaming.sentence_conjunctions" => json!(streaming().sentence_conjunctions),
        "streaming.sentence_conjunction_gap_secs" => {
            f32_json(streaming().sentence_conjunction_gap_secs)
        }
        "streaming.idle_stop_secs" => f32_json(streaming().idle_stop_secs),
        "streaming.idle_warning_secs" => f32_json(streaming().idle_warning_secs),
        "streaming_recovery.enabled" => {
            json!(cfg.streaming_recovery.unwrap_or_default().enabled)
        }
        "streaming_recovery.stop_timeout_secs" => {
            json!(cfg.streaming_recovery.unwrap_or_default().stop_timeout_secs)
        }
        "eager.enabled" => json!(cfg.effective_eager_quiet().enabled),
        "eager.chunk_secs" => f32_json(cfg.effective_eager_quiet().chunk_secs),
        "inference.unload_after_idle_secs" => json!(cfg.unload_after_idle_secs()),
        "meeting.chunk_duration_secs" => json!(cfg.meeting.chunk_duration_secs),
        "meeting.max_duration_mins" => json!(cfg.meeting.max_duration_mins),
        "meeting.retain_audio" => json!(cfg.meeting.retain_audio),
        "meeting.post_meeting_command" => opt_str(cfg.meeting.post_meeting_command.as_ref()),
        "meeting.share.command" => opt_str(cfg.meeting.share.command.as_ref()),
        "meeting.actions.remind_in_mins" => json!(cfg.meeting.actions.remind_in_mins),
        "meeting.actions.todoist_project_id" => {
            opt_str(cfg.meeting.actions.todoist_project_id.as_ref())
        }
        "meeting.actions.todoist_token_file" => {
            opt_str(cfg.meeting.actions.todoist_token_file.as_ref())
        }
        "meeting.share.timeout_secs" => json!(cfg.meeting.share.timeout_secs),
        "meeting.share.folder" => json!(cfg.meeting.share.folder),
        "meeting.post_meeting_timeout_secs" => json!(cfg.meeting.post_meeting_timeout_secs),
        "meeting.show_view_on_start" => json!(cfg.meeting.show_view_on_start),
        "meeting.view" => json!(cfg.meeting.view),
        // Two places are all an opacity needs, and an f32 such as 0.8 would
        // otherwise read back as 0.800000011920929.
        "meeting.view_opacity" => json!((cfg.meeting.view_opacity as f64 * 100.0).round() / 100.0),
        "meeting.calendar.command" => json!(cfg.meeting.calendar.command),
        "meeting.calendar.window_mins" => json!(cfg.meeting.calendar.window_mins),
        "meeting.calendar.timeout_secs" => json!(cfg.meeting.calendar.timeout_secs),
        "meeting.auto_label_from_title" => json!(cfg.meeting.auto_label_from_title),
        "meeting.speaker_names" => json!(cfg.meeting.speaker_names),
        "meeting.speaker_events_path" => json!(cfg.meeting.speaker_events_path),
        "meeting.announce_recording" => json!(cfg.meeting.announce_recording),
        "meeting.announcement_file" => opt_str(cfg.meeting.announcement_file.as_ref()),
        "meeting.announcement_voice" => json!(cfg.meeting.announcement_voice),
        "meeting.announcement_volume" => f32_json(cfg.meeting.announcement_volume),
        "meeting.storage_path" => json!(cfg.meeting.storage_path),
        "meeting.audio.mic_device" => json!(cfg.meeting.audio.mic_device),
        "meeting.audio.echo_guard" => json!(cfg.meeting.audio.echo_guard),
        "meeting.audio.echo_fuzzy_max_words" => json!(cfg.meeting.audio.echo_fuzzy_max_words),
        "meeting.audio.vad_threshold" => json!(cfg.meeting.audio.vad_threshold),
        "meeting.diarization.backend" => json!(cfg.meeting.diarization.backend),
        "meeting.diarization.max_speakers" => json!(cfg.meeting.diarization.max_speakers),
        "meeting.diarization.similarity_threshold" => {
            json!(cfg.meeting.diarization.similarity_threshold)
        }
        "meeting.diarization.min_segment_ms" => json!(cfg.meeting.diarization.min_segment_ms),
        "meeting.diarization.vad_window_secs" => json!(cfg.meeting.diarization.vad_window_secs),
        "meeting.diarization.vad_hop_secs" => json!(cfg.meeting.diarization.vad_hop_secs),
        "meeting.diarization.vad_rms_floor" => json!(cfg.meeting.diarization.vad_rms_floor),
        "meeting.diarization.model_path" => opt_str(cfg.meeting.diarization.model_path.as_ref()),
        "meeting.summary.backend" => json!(cfg.meeting.summary.backend),
        "meeting.summary.ollama_url" => json!(cfg.meeting.summary.ollama_url),
        "meeting.summary.ollama_model" => json!(cfg.meeting.summary.ollama_model),
        "meeting.summary.remote_endpoint" => opt_str(cfg.meeting.summary.remote_endpoint.as_ref()),
        "meeting.summary.remote_api_key" => opt_str(cfg.meeting.summary.remote_api_key.as_ref()),
        "meeting.summary.omarchy_model" => opt_str(cfg.meeting.summary.omarchy_model.as_ref()),
        "meeting.summary.openai_url" => opt_str(cfg.meeting.summary.openai_url.as_ref()),
        "meeting.summary.openai_model" => opt_str(cfg.meeting.summary.openai_model.as_ref()),
        "meeting.summary.openai_api_key_file" => {
            opt_str(cfg.meeting.summary.openai_api_key_file.as_ref())
        }
        "meeting.summary.timeout_secs" => json!(cfg.meeting.summary.timeout_secs),
        "meeting.detect.enabled" => json!(cfg.meeting.detect.is_enabled()),
        "meeting.detect.auto_record_apps" => match cfg.meeting.detect.auto_record_apps.as_slice() {
            [] => Json::Null,
            apps => json!(apps.join(",")),
        },
        "meeting.detect.debounce_secs" => json!(cfg.meeting.detect.debounce_secs),
        "meeting.detect.on_call_end" => json!(cfg.meeting.detect.on_call_end),
        "meeting.detect.stop_grace_secs" => json!(cfg.meeting.detect.stop_grace_secs),
        "meeting.summary.auto" => {
            json!(crate::meeting::assistant::AssistantSettings::from_config(cfg).auto_summary())
        }
        "meeting.assistant.local_only" => json!(cfg.meeting.assistant.local_only),
        "meeting.assistant.agent" => opt_str(cfg.meeting.assistant.agent.as_ref()),
        "meeting.assistant.timeout_secs" => json!(cfg.meeting.assistant.timeout_secs),
        "meeting.assistant.max_transcript_chars" => {
            json!(cfg.meeting.assistant.max_transcript_chars)
        }
        "meeting.assistant.open_command" => opt_str(cfg.meeting.assistant.open_command.as_ref()),
        "history.enabled" => json!(cfg.history.enabled),
        "history.paused" => json!(cfg.history.paused),
        "history.retention_days" => json!(cfg.history.retention_days),
        "history.exclude_apps" => json!(cfg.history.exclude_apps.join(",")),
        "history.record_app" => json!(cfg.history.record_app),
        "history.record_window_title" => json!(cfg.history.record_window_title),
        "api.enabled" => json!(cfg.api.enabled),
        "api.host" => json!(cfg.api.host),
        "api.port" => json!(cfg.api.port),
        "api.max_upload_mb" => json!(cfg.api.max_upload_mb),
        "api.max_audio_secs" => json!(cfg.api.max_audio_secs),
        "api.max_queued_requests" => json!(cfg.api.max_queued_requests),
        "api.api_key_file" => opt_str(cfg.api.api_key_file.as_ref()),

        _ => return None,
    };
    Some(v)
}

// ---------------------------------------------------------------------------
// JSON document assembly
// ---------------------------------------------------------------------------

/// The literal value present in the config file for this key, or `Null` when
/// the key is absent. Typed according to the spec so a hand-edited
/// `volume = 1` still reports as a number rather than an integer surprise.
fn file_value(editor: &ConfigEditor, spec: &KeySpec) -> Json {
    let Some(v) = editor.get_toml_value(spec.table, spec.field) else {
        return Json::Null;
    };
    match spec.ty {
        KeyType::Bool => v.as_bool().map(|b| json!(b)).unwrap_or(Json::Null),
        KeyType::Int { .. } => v.as_integer().map(|n| json!(n)).unwrap_or(Json::Null),
        KeyType::Float { .. } => v
            .as_float()
            .or_else(|| v.as_integer().map(|n| n as f64))
            .map(|f| json!(f))
            .unwrap_or(Json::Null),
        KeyType::StringList => v
            .as_array()
            .map(|items| {
                json!(items
                    .iter()
                    .filter_map(|item| item.as_str())
                    .collect::<Vec<_>>())
            })
            .unwrap_or(Json::Null),
        _ => match v.as_str() {
            Some(s) => json!(s),
            // Booleans stored for multi-type enum keys such as `parakeet.streaming`
            // (false/true/"native"/"window") report as their canonical choice string;
            // `whisper.language` accepts an array form and joins it with commas.
            None => match v.as_bool() {
                Some(b) => json!(if b { "true" } else { "false" }),
                None => v
                    .as_array()
                    .map(|a| {
                        let joined: Vec<&str> = a.iter().filter_map(|i| i.as_str()).collect();
                        json!(joined.join(","))
                    })
                    .unwrap_or(Json::Null),
            },
        },
    }
}

/// What is wrong with a key's current value, when the value asks for
/// something that cannot run. A settings UI shows it under the row, so the
/// switch is never on without saying why it is doing nothing.
///
/// LARD cleanup has one when it is on with no model installed, or with
/// dictation that is not known to be English (#696). The declared dictation
/// language has one when the engine's language or the model overrides it.
pub fn key_notice(spec: &KeySpec, cfg: &Config) -> Option<String> {
    match spec.key {
        "text.lard_disfluency" => crate::setup::lard::problem(cfg).map(|p| p.summary()),
        "text.language" => cfg.text_language_conflict(),
        _ => None,
    }
}

/// One entry in the schema document's `keys` array.
fn key_json(spec: &KeySpec, cfg: &Config, editor: &ConfigEditor) -> Json {
    let mut o = Map::new();
    o.insert("key".into(), json!(spec.key));
    o.insert("type".into(), json!(spec.ty.tag()));
    match spec.ty {
        KeyType::Int { min, max } => {
            o.insert("min".into(), json!(min));
            o.insert("max".into(), json!(max));
        }
        KeyType::Float { min, max } => {
            o.insert("min".into(), json!(min));
            o.insert("max".into(), json!(max));
        }
        KeyType::Enum { choices, open } => {
            if spec.key == "whisper.mode" {
                // Remote Whisper is configured from the Cloud page; Local offers
                // only local and cli while config files and `config set` still
                // accept `remote`.
                o.insert("choices".into(), json!(["local", "cli"]));
            } else {
                o.insert("choices".into(), json!(choices));
            }
            if open {
                o.insert("open".into(), json!(true));
            }
        }
        KeyType::DynamicEnum { source } => {
            o.insert("source".into(), json!(source));
            // Styles accept values outside the discovered list (package
            // paths, packages installed later); models and devices do not.
            if source == "styles" {
                o.insert("open".into(), json!(true));
            }
            // The engine lists come from the engine descriptor, so they are
            // known here and listed like a closed enum's.
            match source {
                "local_engines" => {
                    o.insert("choices".into(), json!(super::local_engine_names()));
                }
                "cloud_engines" => {
                    o.insert("choices".into(), json!(super::cloud_engine_names()));
                }
                _ => {}
            }
        }
        _ => {}
    }
    o.insert("section".into(), json!(effective_section(spec)));
    o.insert("label".into(), json!(spec.label));
    o.insert("description".into(), json!(spec.description));
    o.insert("value".into(), resolve(spec.key, cfg).unwrap_or(Json::Null));
    o.insert("file_value".into(), file_value(editor, spec));
    o.insert("engine".into(), json!(spec.engine));
    o.insert("compiled".into(), json!(spec.compiled()));
    o.insert("restart_required".into(), json!(spec.restart_required));
    // Additive and only present when set, like `open`: older consumers ignore it.
    if spec.onnx_model_only {
        o.insert("onnx_model_only".into(), json!(true));
    }
    // Additive too, and only present while there is something to say.
    if let Some(notice) = key_notice(spec, cfg) {
        o.insert("notice".into(), json!(notice));
    }
    Json::Object(o)
}

/// Build the `voxtype config schema --json` document.
pub fn schema_json(cfg: &Config, path: &Path, editor: &ConfigEditor) -> Json {
    let keys: Vec<Json> = scalar_keys().map(|s| key_json(s, cfg, editor)).collect();
    let replacements: Map<String, Json> = cfg
        .text
        .replacements
        .iter()
        .map(|(k, v)| (k.clone(), json!(v)))
        .collect();
    let language_weights: Map<String, Json> = cfg
        .whisper
        .language_weights
        .iter()
        .map(|(k, v)| (k.clone(), f32_json(*v)))
        .collect();
    let profiles = serde_json::to_value(&cfg.profiles).unwrap_or_else(|_| json!({}));
    // `voxtype_version` is this CLI's build. `daemon_version` is what is
    // actually serving dictation, which is routinely a different thing: an
    // upgrade installed but not restarted, an ExecStart override pointing at
    // a private build, or a /usr/local install shadowing a packaged one. A
    // settings UI that shows only the former tells the user a fix is live
    // while the process without it is still running.
    let daemon = crate::daemon_status::running_version();
    json!({
        "schema_version": SCHEMA_VERSION,
        "voxtype_version": env!("CARGO_PKG_VERSION"),
        "daemon_version": daemon.version(),
        "daemon_version_label": daemon.describe(),
        "daemon_version_differs": daemon.differs_from_caller(),
        "config_path": path.display().to_string(),
        "engine": cfg.engine.name(),
        "keys": keys,
        // Values set through a command and never stored in config.toml.
        "secrets": [crate::meeting::calendar::source::schema_entry(
            &crate::meeting::calendar::source::Store::new(
                crate::meeting::calendar::source::Store::default_dir(),
            ),
        )],
        "replacements": Json::Object(replacements),
        "language_weights": Json::Object(language_weights),
        "profiles": profiles,
        "profile_keys": profile_keys_json(),
        "section_aliases": { "Engine": "Local" },
        "cli_features": CLI_FEATURES,
        // The `whisper.remote_provider` presets, one object per preset,
        // shaped like `voxtype info presets --json`.
        "remote_presets": crate::setup::remote::presets_json(cfg),
    })
}

/// What this CLI accepts beyond what older versions did, so a settings
/// surface can check before passing a flag an older voxtype would reject.
/// Additive: a name is never removed or renamed once listed.
pub const CLI_FEATURES: &[&str] = &[
    // `config set ... --json` and `config unset ... --json`.
    "config-set-json",
    "config-set-stdin",
    "config-unset-json",
    // `config rename-profile OLD NEW`, and its `--json`.
    "config-rename-profile",
    "config-rename-profile-json",
    // `config set|unset profiles.<name>.<field>` and `profile_keys` here.
    "profile-keys",
    // `config select-model ... --keep-source`.
    "select-model-keep-source",
    // `setup first-run [--json | --download]`.
    "setup-first-run",
    // `keys set|remove <id> --json` (including remote presets).
    "keys-set",
    // `keys check <id> --json`.
    "keys-check",
    // `ready` and `problem` in status --extended's dictation object.
    "dictation-ready",
    // `keys set|remove|status [--json]`.
    "keys-set",
    // `cloud trial --yes --json`, `cloud status [--online] --json` and
    // `cloud device-id --json`.
    "cloud-trial",
];

/// Build the `voxtype config get --json` document: every allowlisted key
/// mapped to its resolved value, plus the replacements map.
pub fn get_all_json(cfg: &Config) -> Json {
    let mut o = Map::new();
    for spec in scalar_keys() {
        o.insert(
            spec.key.to_string(),
            resolve(spec.key, cfg).unwrap_or(Json::Null),
        );
    }
    let replacements: Map<String, Json> = cfg
        .text
        .replacements
        .iter()
        .map(|(k, v)| (k.clone(), json!(v)))
        .collect();
    o.insert(REPLACEMENTS_TABLE.to_string(), Json::Object(replacements));
    let language_weights: Map<String, Json> = cfg
        .whisper
        .language_weights
        .iter()
        .map(|(k, v)| (k.clone(), f32_json(*v)))
        .collect();
    o.insert(
        LANGUAGE_WEIGHTS_TABLE.to_string(),
        Json::Object(language_weights),
    );
    o.insert(
        "profiles".to_string(),
        serde_json::to_value(&cfg.profiles).unwrap_or_else(|_| json!({})),
    );
    Json::Object(o)
}

/// Resolved value of a single key, including map entries.
pub fn resolve_found(found: &Found, cfg: &Config) -> Json {
    match found {
        Found::Key(s) => resolve(s.key, cfg).unwrap_or(Json::Null),
        Found::MapEntry { spec, entry } if spec.table == LANGUAGE_WEIGHTS_TABLE => {
            match cfg.whisper.language_weights.get(entry) {
                Some(&v) => f32_json(v),
                None => Json::Null,
            }
        }
        Found::MapEntry { entry, .. } => match cfg.text.replacements.get(entry) {
            Some(v) => json!(v),
            None => Json::Null,
        },
    }
}

/// Literal file value of a single key, including map entries.
pub fn file_value_found(found: &Found, editor: &ConfigEditor) -> Json {
    match found {
        Found::Key(s) => file_value(editor, s),
        Found::MapEntry { spec, entry } if spec.ty == KeyType::MapFloat => editor
            .get_float(spec.table, entry)
            .map(|f| json!(f))
            .unwrap_or(Json::Null),
        Found::MapEntry { spec, entry } => editor
            .get_string(spec.table, entry)
            .map(|s| json!(s))
            .unwrap_or(Json::Null),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::load_config;
    use crate::config_set;
    use std::collections::HashSet;
    use std::fs;
    use std::path::PathBuf;

    fn temp_config() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, crate::config::default_config_content()).unwrap();
        (dir, path)
    }

    /// A valid value to write when exercising a key generically.
    fn sample(spec: &KeySpec) -> String {
        match spec.ty {
            KeyType::Bool => "true".to_string(),
            KeyType::Int { min, max } => {
                // Prefer a value that isn't the default so a no-op write
                // can't pass the round-trip by accident.
                let mid = min + (max - min) / 3;
                mid.to_string()
            }
            KeyType::Float { min, max } => {
                // 0.25 steps are exact in binary floating point, so the
                // f32 fields don't come back with a long mantissa.
                let v = if min <= 0.25 && max >= 0.25 {
                    0.25
                } else {
                    min
                };
                v.to_string()
            }
            KeyType::Enum { choices, .. } => choices[choices.len() - 1].to_string(),
            // The setup keys only keep an engine of their own source.
            KeyType::DynamicEnum {
                source: "local_engines",
            } => "parakeet".to_string(),
            KeyType::DynamicEnum {
                source: "cloud_engines",
            } => "remote".to_string(),
            KeyType::DynamicEnum { source: "models" } if spec.key == "parakeet.model" => {
                "parakeet-ultra-Q4_K_M.gguf".to_string()
            }
            KeyType::DynamicEnum { .. } => "test-value".to_string(),
            KeyType::String => "test-value".to_string(),
            KeyType::StringList => match spec.key {
                "output.driver_order" => "wtype, dotool".to_string(),
                "vocabulary.terms" | "whisper.remote_keywords" => "Voxtype, PipeWire".to_string(),
                "hotkey.additional_keys" => "RIGHTALT, F13".to_string(),
                key if key.starts_with("streaming.") => "to, of".to_string(),
                _ => "en, es".to_string(),
            },
            KeyType::MapString => "test-value".to_string(),
            KeyType::MapFloat => "0.5".to_string(),
        }
    }

    #[test]
    fn keys_are_unique() {
        let mut seen = HashSet::new();
        for s in CONFIG_KEYS {
            assert!(
                seen.insert(s.key),
                "duplicate key in CONFIG_KEYS: {}",
                s.key
            );
        }
    }

    #[test]
    fn keys_agree_with_their_table_and_field() {
        for s in CONFIG_KEYS {
            let expected = if s.table.is_empty() {
                s.field.to_string()
            } else {
                format!("{}.{}", s.table, s.field)
            };
            assert_eq!(
                s.key, expected,
                "key '{}' does not match table '{}' + field '{}'",
                s.key, s.table, s.field
            );
        }
    }

    #[test]
    fn sections_are_known() {
        for s in CONFIG_KEYS {
            let section = effective_section(s);
            assert!(
                SECTIONS.contains(&section),
                "key '{}' has unknown section '{}'",
                s.key,
                section
            );
        }
    }

    #[test]
    fn option_b_splits_engine_into_local_and_cloud_with_alias() {
        let cfg = Config::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let editor = ConfigEditor::load_from_path(path.clone()).unwrap();
        let doc = schema_json(&cfg, &path, &editor);
        assert_eq!(doc["section_aliases"]["Engine"], json!("Local"));
        assert_eq!(section_alias("Engine"), "Local");
        assert_eq!(section_alias("Cloud"), "Cloud");
        let keys = doc["keys"].as_array().unwrap();
        let find = |k: &str| keys.iter().find(|entry| entry["key"] == k).unwrap();
        assert_eq!(find("whisper.model")["section"], json!("Local"));
        assert_eq!(find("whisper.mode")["choices"], json!(["local", "cli"]));
        assert_eq!(find("whisper.remote_endpoint")["section"], json!("Cloud"));
        assert_eq!(find("dictation.cloud_engine")["section"], json!("Cloud"));
        assert_eq!(find("soniox.region")["section"], json!("Cloud"));
        assert!(CLI_FEATURES.contains(&"keys-set"));
        assert!(CLI_FEATURES.contains(&"keys-check"));
        assert!(CLI_FEATURES.contains(&"cloud-trial"));
    }

    #[test]
    fn profile_keys_parse_and_reach_the_schema() {
        let key = find_profile_key("profiles.cs.engine").unwrap().unwrap();
        assert_eq!(
            (key.name.as_str(), key.field.unwrap().field),
            ("cs", "engine")
        );
        assert!(find_profile_key("profiles.cs")
            .unwrap()
            .unwrap()
            .field
            .is_none());
        assert!(find_profile_key("profiles.cs.nope").is_err());
        assert!(find_profile_key("profiles.a.b.c").is_err());
        assert!(find_profile_key("profiles.\"a b\".engine").is_err());
        assert!(find_profile_key("output.mode").unwrap().is_none());
        for spec in PROFILE_KEYS {
            assert!(!spec.restart_required, "{}", spec.key);
            assert!(spec.key.ends_with(spec.field), "{}", spec.key);
        }
        let choices = profile_engine_choices();
        assert_eq!(&choices[..2], &["local", "cloud"]);
        assert!(choices.contains(&"remote") && choices.contains(&"soniox"));
        assert!(CLI_FEATURES.contains(&"config-set-json"));
        let doc = profile_keys_json();
        assert_eq!(doc.as_array().unwrap().len(), PROFILE_KEYS.len());
        assert_eq!(doc[0]["key"], "profiles.<name>.engine");
        assert_eq!(doc[0]["choices"][0], "local");
    }

    /// Invariant 1: no key can be listed without a way to read it back.
    ///
    /// This is what catches keys the TUI writes but the loader ignores.
    /// voxtype's config structs don't use `deny_unknown_fields`, so writing
    /// a nonexistent path succeeds silently — only a read-back exposes it.
    #[test]
    fn schema_has_a_resolver_for_every_key() {
        let cfg = Config::default();
        for s in CONFIG_KEYS {
            assert!(
                resolve(s.key, &cfg).is_some(),
                "no resolve() arm for '{}'; either add one or drop the key",
                s.key
            );
        }
    }

    /// Invariant 2: every key round-trips through the real loader.
    ///
    /// Write a sample value with the generic setter, reload the file through
    /// `load_config`, and check the resolved value is what we wrote. A key
    /// pointing at a TOML path the config structs don't have fails here.
    #[test]
    fn every_key_round_trips_through_the_config_loader() {
        for s in scalar_keys() {
            let (_dir, path) = temp_config();
            let value = sample(s);
            let typed = validate_value(s, &value)
                .unwrap_or_else(|e| panic!("sample '{}' rejected for {}: {}", value, s.key, e));

            let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
            apply(&mut ed, &Found::Key(s), &typed);
            ed.save()
                .unwrap_or_else(|e| panic!("save failed after setting {}: {}", s.key, e));

            // Parse the saved file directly rather than going through
            // `load_config`, which applies process env overrides (such as
            // VOXTYPE_WHISPER_API_KEY from a developer's shell, #719).
            let contents = std::fs::read_to_string(&path).unwrap();
            let cfg = crate::config::parse::parse_config_with_defaults(&contents)
                .unwrap_or_else(|e| panic!("reload failed after setting {}: {}", s.key, e));
            let got = resolve(s.key, &cfg).unwrap();
            assert_eq!(
                got,
                typed.to_json(),
                "{} did not round-trip: wrote {:?}, read back {:?}",
                s.key,
                typed.to_json(),
                got
            );
        }
    }

    #[test]
    fn assemblyai_language_list_round_trips_and_rejects_unknown_codes() {
        let (_dir, path) = temp_config();
        let key = "assemblyai.language_codes";
        for (input, expected) in [
            ("en", json!(["en"])),
            ("en, es", json!(["en", "es"])),
            ("auto", json!([])),
        ] {
            let written = config_set::set_key(path.clone(), key, input).unwrap();
            assert_eq!(written.value.to_json(), expected);
            let cfg = load_config(Some(&path)).unwrap();
            let editor = ConfigEditor::load_from_path(path.clone()).unwrap();
            let doc = schema_json(&cfg, &path, &editor);
            let entry = doc["keys"]
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["key"] == key)
                .unwrap();
            assert_eq!(entry["type"], "string_list");
            assert_eq!(entry["value"], expected);
            assert_eq!(entry["file_value"], expected);
        }

        let before = fs::read_to_string(&path).unwrap();
        let error = config_set::set_key(path.clone(), key, "en, en-US").unwrap_err();
        assert_eq!(error.exit_code(), 2);
        assert!(error.to_string().contains("en-US"));
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn output_driver_order_validates_drivers_and_round_trips() {
        let (_dir, path) = temp_config();
        let written =
            config_set::set_key(path.clone(), "output.driver_order", "kwintype, wtype").unwrap();
        assert_eq!(written.value.to_json(), json!(["kwin-type", "wtype"]));
        let cfg = load_config(Some(&path)).unwrap();
        assert_eq!(
            cfg.output.driver_order,
            Some(vec![
                crate::config::OutputDriver::KwinType,
                crate::config::OutputDriver::Wtype,
            ])
        );

        let written = config_set::set_key(
            path.clone(),
            "output.driver_order",
            "wl-ime-type, clipboard",
        )
        .unwrap();
        assert_eq!(written.value.to_json(), json!(["wl-ime-type", "clipboard"]));
        let cfg = load_config(Some(&path)).unwrap();
        assert_eq!(
            cfg.output.driver_order,
            Some(vec![
                crate::config::OutputDriver::WlImeType,
                crate::config::OutputDriver::Clipboard,
            ])
        );

        let before = fs::read_to_string(&path).unwrap();
        let err =
            config_set::set_key(path.clone(), "output.driver_order", "wtype, bogus").unwrap_err();
        assert_eq!(err.exit_code(), 2);
        assert!(err.to_string().contains("bogus"));
        assert_eq!(fs::read_to_string(&path).unwrap(), before);

        let empty_err =
            config_set::set_key(path.clone(), "output.driver_order", " , ").unwrap_err();
        assert_eq!(empty_err.exit_code(), 2);
    }

    #[test]
    fn vocabulary_terms_round_trips_via_config_set() {
        let (_dir, path) = temp_config();
        let written =
            config_set::set_key(path.clone(), "vocabulary.terms", "Voxtype, Omarchy menu").unwrap();
        assert_eq!(written.value.to_json(), json!(["Voxtype", "Omarchy menu"]));
        let cfg = load_config(Some(&path)).unwrap();
        assert_eq!(cfg.vocabulary.terms, vec!["Voxtype", "Omarchy menu"]);
    }

    #[test]
    fn whisper_remote_keywords_round_trips_via_config_set() {
        let (_dir, path) = temp_config();
        let written = config_set::set_key(
            path.clone(),
            "whisper.remote_keywords",
            " Voxtype , , PipeWire ",
        )
        .unwrap();
        assert_eq!(written.value.to_json(), json!(["Voxtype", "PipeWire"]));
        let cfg = load_config(Some(&path)).unwrap();
        assert_eq!(cfg.whisper.remote_keywords, vec!["Voxtype", "PipeWire"]);

        let editor = ConfigEditor::load_from_path(path.clone()).unwrap();
        let doc = schema_json(&cfg, &path, &editor);
        let entry = doc["keys"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["key"] == "whisper.remote_keywords")
            .unwrap();
        assert_eq!(entry["section"], "Cloud");
        assert_eq!(entry["type"], "string_list");
        assert_eq!(entry["value"], json!(["Voxtype", "PipeWire"]));
        assert_eq!(entry["file_value"], json!(["Voxtype", "PipeWire"]));
    }

    #[test]
    fn whisper_language_weights_round_trip_and_reject_invalid_via_config_set() {
        let (_dir, path) = temp_config();

        // Placeholder is rejected; concrete entries normalize case and round-trip.
        assert!(find_key("whisper.language_weights.<lang>").is_none());
        let written =
            config_set::set_key(path.clone(), "whisper.language_weights.PL", "0.5").unwrap();
        assert_eq!(written.key, "whisper.language_weights.pl");
        assert_eq!(written.value.to_json(), json!(0.5));
        config_set::set_key(path.clone(), "whisper.language_weights.en", "1.0").unwrap();

        let cfg = load_config(Some(&path)).unwrap();
        assert_eq!(cfg.whisper.language_weights.get("pl"), Some(&0.5));
        assert_eq!(cfg.whisper.language_weights.get("en"), Some(&1.0));

        let found_pl = find_key("whisper.language_weights.PL").unwrap();
        assert_eq!(resolve_found(&found_pl, &cfg), json!(0.5));
        let editor = ConfigEditor::load_from_path(path.clone()).unwrap();
        assert_eq!(file_value_found(&found_pl, &editor), json!(0.5));

        let doc = schema_json(&cfg, &path, &editor);
        assert_eq!(doc["language_weights"]["pl"], json!(0.5));
        assert!(!doc["keys"]
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k["key"] == json!("whisper.language_weights.<lang>")));

        // Negative, NaN, inf, and non-numeric weights are rejected without touching the file.
        let before = fs::read_to_string(&path).unwrap();
        for bad in ["-0.5", "NaN", "inf", "-inf", "1e40", "nope"] {
            let err =
                config_set::set_key(path.clone(), "whisper.language_weights.pl", bad).unwrap_err();
            assert_eq!(err.exit_code(), 2, "{bad}: {err}");
            assert_eq!(fs::read_to_string(&path).unwrap(), before, "{bad}");
        }

        // Unset removes just the targeted language.
        config_set::unset_key(path.clone(), "whisper.language_weights.pl").unwrap();
        let cfg = load_config(Some(&path)).unwrap();
        assert!(!cfg.whisper.language_weights.contains_key("pl"));
        assert_eq!(cfg.whisper.language_weights.get("en"), Some(&1.0));
    }

    #[test]
    fn hotkey_additional_keys_round_trips_via_config_set() {
        let (_dir, path) = temp_config();
        let written =
            config_set::set_key(path.clone(), "hotkey.additional_keys", "RIGHTALT, F13").unwrap();
        assert_eq!(written.value.to_json(), json!(["RIGHTALT", "F13"]));
        let cfg = load_config(Some(&path)).unwrap();
        assert_eq!(cfg.hotkey.additional_keys, vec!["RIGHTALT", "F13"]);

        let cleared = config_set::set_key(path.clone(), "hotkey.additional_keys", "").unwrap();
        assert_eq!(cleared.value.to_json(), json!([]));
        let cfg = load_config(Some(&path)).unwrap();
        assert!(cfg.hotkey.additional_keys.is_empty());
    }

    /// Invariant 3: every closed enum choice deserializes.
    #[test]
    fn every_enum_choice_deserializes() {
        for s in scalar_keys() {
            let KeyType::Enum { choices, open } = s.ty else {
                continue;
            };
            if open {
                // Open enums accept anything; the listed values are hints.
                continue;
            }
            for choice in choices {
                if s.key == "engine" {
                    // Enum deserialization is independent of installed weights.
                    // Activation/persistence has separate transaction tests.
                    let cfg: crate::config::Config =
                        toml::from_str(&format!("engine = {choice:?}")).unwrap();
                    assert_eq!(cfg.engine.name(), *choice);
                    continue;
                }
                let (_dir, path) = temp_config();
                let typed = validate_value(s, choice).unwrap();
                let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
                apply(&mut ed, &Found::Key(s), &typed);
                ed.save().unwrap_or_else(|e| {
                    panic!("choice '{}' for {} failed validation: {}", choice, s.key, e)
                });
                let cfg = load_config(Some(&path)).unwrap();
                assert_eq!(
                    resolve(s.key, &cfg).unwrap(),
                    json!(choice),
                    "choice '{}' for {} did not survive a reload",
                    choice,
                    s.key
                );
            }
        }
    }

    #[test]
    fn unset_restores_the_default() {
        let (_dir, path) = temp_config();
        let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        ed.set_bool("text", "spoken_punctuation", true);
        ed.save().unwrap();
        assert_eq!(
            resolve(
                "text.spoken_punctuation",
                &load_config(Some(&path)).unwrap()
            )
            .unwrap(),
            json!(true)
        );

        let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        ed.unset("text", "spoken_punctuation");
        ed.save().unwrap();
        assert_eq!(
            resolve(
                "text.spoken_punctuation",
                &load_config(Some(&path)).unwrap()
            )
            .unwrap(),
            json!(false),
            "unset should fall back to the serde default"
        );
    }

    #[test]
    fn find_key_resolves_scalars_and_map_entries() {
        assert!(matches!(find_key("hotkey.mode"), Some(Found::Key(_))));
        assert!(find_key("hotkey.nope").is_none());
        assert!(find_key("").is_none());

        match find_key("text.replacements.btw") {
            Some(Found::MapEntry { entry, .. }) => assert_eq!(entry, "btw"),
            other => panic!("expected a map entry, got {:?}", other),
        }
        // The placeholder form is documentation, not a settable key.
        assert!(find_key("text.replacements.<from>").is_none());
        // A bare dotted tail would be ambiguous with a nested table; quote it.
        assert!(find_key("text.replacements.a.b").is_none());
        assert!(find_key("text.replacements.").is_none());
    }

    fn entry_of(key: &str) -> Option<String> {
        match find_key(key)? {
            Found::MapEntry { entry, .. } => Some(entry),
            Found::Key(s) => panic!("{key} resolved to scalar {}", s.key),
        }
    }

    #[test]
    fn quoted_and_bare_segments_name_the_same_key() {
        for key in [
            "text.replacements.vox type",
            "text.replacements.\"vox type\"",
            "text.replacements.'vox type'",
            "\"text\".'replacements'.\"vox type\"",
            "text . replacements . \"vox type\"",
        ] {
            assert_eq!(entry_of(key).as_deref(), Some("vox type"), "{key}");
        }
        for key in ["osd.position", "\"osd\".\"position\"", "'osd'.position"] {
            match find_key(key) {
                Some(Found::Key(s)) => assert_eq!(s.key, "osd.position", "{key}"),
                other => panic!("{key}: {other:?}"),
            }
        }
        // Escapes in basic strings are decoded; literal strings keep them.
        assert_eq!(
            entry_of("text.replacements.\"say \\\"hi\\\"\"").as_deref(),
            Some("say \"hi\"")
        );
        assert_eq!(
            entry_of("text.replacements.'C:\\path'").as_deref(),
            Some("C:\\path")
        );
    }

    #[test]
    fn quoted_entries_may_contain_dots() {
        assert_eq!(
            entry_of("text.replacements.\"e.g.\"").as_deref(),
            Some("e.g.")
        );
        assert!(find_key("text.replacements.e.g.").is_none());
        // Echoed keys can be pasted back to name the same entry.
        for entry in ["e.g.", "btw", "vox type", " padded", "\"quoted\""] {
            let found = Found::MapEntry {
                spec: CONFIG_KEYS
                    .iter()
                    .find(|s| s.ty == KeyType::MapString)
                    .unwrap(),
                entry: entry.to_string(),
            };
            assert_eq!(
                entry_of(&found.dotted_key()).as_deref(),
                Some(entry),
                "{}",
                found.dotted_key()
            );
        }
    }

    #[test]
    fn malformed_quotes_never_become_part_of_a_name() {
        for key in [
            "text.replacements.\"cone ogres",
            "text.replacements.'cone ogres",
            "text.replacements.\"cone\" ogres",
            "text.replacements.\"\"",
        ] {
            assert!(find_key(key).is_none(), "{key} should be refused");
        }
    }

    #[test]
    fn map_entries_round_trip() {
        let (_dir, path) = temp_config();
        let found = find_key("text.replacements.btw").unwrap();
        let typed = validate_value(found.spec(), "by the way").unwrap();

        let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        apply(&mut ed, &found, &typed);
        ed.save().unwrap();

        let cfg = load_config(Some(&path)).unwrap();
        assert_eq!(
            cfg.text.replacements.get("btw").map(String::as_str),
            Some("by the way")
        );
        assert_eq!(resolve_found(&found, &cfg), json!("by the way"));

        let (table, field) = found.target();
        let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        ed.unset(table, field);
        ed.save().unwrap();
        let cfg = load_config(Some(&path)).unwrap();
        assert!(!cfg.text.replacements.contains_key("btw"));
    }

    #[test]
    fn float_keys_are_written_as_toml_numbers() {
        // Regression for #451: a formatted string here makes the daemon
        // refuse to load the config it just wrote.
        let (_dir, path) = temp_config();
        let spec = scalar_keys()
            .find(|s| s.key == "audio.feedback.volume")
            .unwrap();
        let typed = validate_value(spec, "0.25").unwrap();
        let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        apply(&mut ed, &Found::Key(spec), &typed);
        ed.save().unwrap();

        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("volume = 0.25"),
            "expected a bare TOML float, got: {}",
            text
        );
        assert!(!text.contains("volume = \"0.25\""));
    }

    #[test]
    fn validate_rejects_out_of_range_and_unknown_choices() {
        let vol = scalar_keys()
            .find(|s| s.key == "audio.feedback.volume")
            .unwrap();
        assert!(matches!(
            validate_value(vol, "2.0"),
            Err(ValueError::OutOfRange { .. })
        ));
        assert!(matches!(
            validate_value(vol, "loud"),
            Err(ValueError::NotFloat { .. })
        ));

        let mode = scalar_keys().find(|s| s.key == "output.mode").unwrap();
        assert!(matches!(
            validate_value(mode, "telepathy"),
            Err(ValueError::NotAChoice { .. })
        ));

        let dur = scalar_keys()
            .find(|s| s.key == "audio.max_duration_secs")
            .unwrap();
        assert!(matches!(
            validate_value(dur, "0"),
            Err(ValueError::OutOfRange { .. })
        ));
        assert!(matches!(
            validate_value(dur, "1.5"),
            Err(ValueError::NotInt { .. })
        ));
    }

    #[test]
    fn announcement_volume_is_a_live_float_from_silent_to_full() {
        let spec = scalar_keys()
            .find(|s| s.key == "meeting.announcement_volume")
            .unwrap();
        // `meeting start` reads it, so a change applies to the next meeting.
        assert!(!spec.restart_required);
        assert!(matches!(
            validate_value(spec, "0.5"),
            Ok(TypedValue::Float(v)) if v == 0.5
        ));
        assert!(matches!(
            validate_value(spec, "0"),
            Ok(TypedValue::Float(_))
        ));
        assert!(matches!(
            validate_value(spec, "1"),
            Ok(TypedValue::Float(_))
        ));
        for bad in ["1.01", "-0.1", "NaN"] {
            let err = validate_value(spec, bad).unwrap_err();
            assert!(matches!(err, ValueError::OutOfRange { .. }), "{bad}");
            assert!(err.to_string().contains("expected 0 to 1"), "{err}");
        }
        assert!(matches!(
            validate_value(spec, "loud"),
            Err(ValueError::NotFloat { .. })
        ));
        // Read back as written, without f32 widening noise.
        assert_eq!(
            resolve("meeting.announcement_volume", &Config::default()),
            Some(serde_json::json!(0.5))
        );
    }

    #[test]
    fn open_enums_accept_values_outside_their_choice_list() {
        let key = scalar_keys().find(|s| s.key == "hotkey.key").unwrap();
        // F24 is a legitimate evdev key that the TUI's cycle list omits.
        assert_eq!(
            validate_value(key, "F24").unwrap(),
            TypedValue::Str("F24".into())
        );
        assert!(matches!(
            validate_value(key, ""),
            Err(ValueError::Empty { .. })
        ));
    }

    #[test]
    fn bool_accepts_common_spellings() {
        let s = scalar_keys().find(|s| s.key == "hotkey.enabled").unwrap();
        for raw in ["true", "TRUE", "1", "yes", "on"] {
            assert_eq!(validate_value(s, raw).unwrap(), TypedValue::Bool(true));
        }
        for raw in ["false", "0", "no", "off"] {
            assert_eq!(validate_value(s, raw).unwrap(), TypedValue::Bool(false));
        }
        assert!(validate_value(s, "maybe").is_err());
    }

    /// Pin the two `cfg!` blocks that answer "is this engine compiled in?".
    #[test]
    fn feature_gate_agrees_with_config_set() {
        for name in config_set::ENGINE_NAMES {
            if matches!(
                *name,
                "whisper" | "tinyasr" | "deepgram" | "xai" | "assemblyai" | "elevenlabs"
            ) {
                continue; // unconditional engines have no Cargo feature entry
            }
            assert_eq!(
                feature_compiled(name),
                config_set::engine_feature_compiled(name),
                "feature gate for '{}' disagrees with config_set",
                name
            );
        }
    }

    /// Every ONNX engine's keys must be gated, or a user on a whisper-only
    /// build gets told a key works when it does nothing.
    #[test]
    fn onnx_engine_keys_are_feature_gated() {
        for s in CONFIG_KEYS {
            let Some(engine) = s.engine else { continue };
            // Whisper and the cloud clients are always compiled in.
            if matches!(
                engine,
                "whisper"
                    | "tinyasr"
                    | "soniox"
                    | "deepgram"
                    | "xai"
                    | "assemblyai"
                    | "elevenlabs"
                    | "voxtype-cloud"
            ) {
                assert!(
                    s.requires_feature.is_none(),
                    "{} should not be feature-gated; {} is always compiled in",
                    s.key,
                    engine
                );
            } else {
                assert_eq!(
                    s.requires_feature,
                    Some(engine),
                    "{} is an {} key and must be gated on the '{}' feature",
                    s.key,
                    engine,
                    engine
                );
            }
        }
    }

    /// `hotkey.model_modifier` only does something if the user can also name
    /// the model it switches to, so the two keys have to ship together.
    #[test]
    fn the_secondary_model_modifier_has_a_model_to_select() {
        let modifier = scalar_keys()
            .find(|s| s.key == "hotkey.model_modifier")
            .expect("hotkey.model_modifier is missing");
        assert!(modifier.description.contains("whisper.secondary_model"));

        let model = scalar_keys()
            .find(|s| s.key == "whisper.secondary_model")
            .expect(
                "hotkey.model_modifier points at whisper.secondary_model, which has no KeySpec",
            );
        assert_eq!(model.engine, Some("whisper"));
        assert!(
            matches!(model.ty, KeyType::DynamicEnum { source: "models" }),
            "secondary model should be picked from the same list as whisper.model, got {:?}",
            model.ty
        );
    }

    #[test]
    fn engine_choices_match_config_set() {
        assert_eq!(ENGINE_CHOICES, config_set::ENGINE_NAMES);
        let spec = scalar_keys().find(|s| s.key == "engine").unwrap();
        for name in ENGINE_CHOICES {
            assert!(validate_value(spec, name).is_ok(), "engine '{}'", name);
        }
        assert!(validate_value(spec, "nope").is_err());
    }

    #[test]
    fn schema_json_has_the_documented_envelope() {
        let (_dir, path) = temp_config();
        let cfg = load_config(Some(&path)).unwrap();
        let ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        let doc = schema_json(&cfg, &path, &ed);

        assert_eq!(doc["schema_version"], json!(SCHEMA_VERSION));
        assert_eq!(doc["voxtype_version"], json!(env!("CARGO_PKG_VERSION")));
        assert_eq!(doc["config_path"], json!(path.display().to_string()));
        assert_eq!(doc["engine"], json!("parakeet"));
        assert!(doc["replacements"].is_object());
        assert!(doc["profiles"].is_object());
        assert!(doc["profile_keys"].is_array());
        assert_eq!(doc["cli_features"], json!(CLI_FEATURES));
        let secrets = doc["secrets"].as_array().unwrap();
        assert_eq!(secrets[0]["key"], "meeting.calendar.ics_link");
        assert_eq!(secrets[0]["label"], "Calendar (iCal link)");
        let presets = doc["remote_presets"].as_array().unwrap();
        let ids: Vec<&str> = presets.iter().filter_map(|p| p["id"].as_str()).collect();
        assert_eq!(ids, crate::config::REMOTE_PROVIDER_IDS);

        let keys = doc["keys"].as_array().unwrap();
        assert_eq!(keys.len(), scalar_keys().count());
        for k in keys {
            for field in [
                "key",
                "type",
                "section",
                "label",
                "description",
                "value",
                "file_value",
                "engine",
                "compiled",
                "restart_required",
            ] {
                assert!(
                    k.get(field).is_some(),
                    "key entry missing '{}': {}",
                    field,
                    k
                );
            }
            let ty = k["type"].as_str().unwrap();
            assert!(
                [
                    "bool",
                    "int",
                    "float",
                    "string",
                    "string_list",
                    "enum",
                    "dynamic_enum"
                ]
                .contains(&ty),
                "unexpected type tag '{}' in the schema document",
                ty
            );
            match ty {
                "int" | "float" => {
                    assert!(k.get("min").is_some() && k.get("max").is_some(), "{}", k)
                }
                "enum" => assert!(k["choices"].is_array(), "{}", k),
                "dynamic_enum" => assert!(k["source"].is_string(), "{}", k),
                _ => {}
            }
        }
        // MapString families are exposed via `replacements`, not `keys`.
        assert!(!keys
            .iter()
            .any(|k| k["key"] == json!("text.replacements.<from>")));
    }

    #[test]
    fn schema_json_reports_file_values_and_nulls() {
        let (_dir, path) = temp_config();
        let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        ed.set_string("hotkey", "mode", "toggle");
        ed.save().unwrap();

        let cfg = load_config(Some(&path)).unwrap();
        let ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        let doc = schema_json(&cfg, &path, &ed);
        let keys = doc["keys"].as_array().unwrap();

        let mode = keys
            .iter()
            .find(|k| k["key"] == json!("hotkey.mode"))
            .unwrap();
        assert_eq!(mode["value"], json!("toggle"));
        assert_eq!(mode["file_value"], json!("toggle"));

        // An optional field nobody set reports null on both sides.
        let prompt = keys
            .iter()
            .find(|k| k["key"] == json!("whisper.initial_prompt"))
            .unwrap();
        assert_eq!(prompt["file_value"], Json::Null);
    }

    #[test]
    fn decoder_type_is_flagged_onnx_model_only_and_nothing_else_is() {
        let (_dir, path) = temp_config();
        let cfg = load_config(Some(&path)).unwrap();
        let ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        let doc = schema_json(&cfg, &path, &ed);
        let flagged: Vec<&str> = doc["keys"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|k| k.get("onnx_model_only").is_some())
            .map(|k| {
                // Only ever emitted as `true`; absence means "applies to any model".
                assert_eq!(k["onnx_model_only"], json!(true), "{}", k);
                k["key"].as_str().unwrap()
            })
            .collect();
        assert_eq!(flagged, ["parakeet.model_type"]);

        let spec = scalar_keys()
            .find(|s| s.key == "parakeet.model_type")
            .unwrap();
        assert!(spec.onnx_model_only);
        assert_eq!(spec.engine, Some("parakeet"));
    }

    /// The settings panel is built from this document. A LARD switch that is
    /// on with nothing to run carries a notice; otherwise the field is absent.
    #[test]
    fn lard_key_carries_a_notice_only_while_it_cannot_run() {
        let (_dir, path) = temp_config();
        let ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        let mut cfg = load_config(Some(&path)).unwrap();
        cfg.engine = crate::config::TranscriptionEngine::Whisper;
        cfg.whisper.language = LanguageConfig::Single("en".into());
        cfg.text.lard_model_path = Some("/nonexistent/voxtype-test/lard.vxdf".into());

        let notices = |cfg: &Config| -> Vec<(String, String)> {
            schema_json(cfg, &path, &ed)["keys"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|k| {
                    Some((
                        k["key"].as_str()?.to_string(),
                        k.get("notice")?.as_str()?.to_string(),
                    ))
                })
                .collect()
        };

        // Off: nothing to say, whatever the model path is.
        assert_eq!(notices(&cfg), []);

        cfg.text.lard_disfluency = true;
        let found = notices(&cfg);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].0, "text.lard_disfluency");
        assert!(found[0].1.contains("/nonexistent/voxtype-test/lard.vxdf"));
        assert!(found[0]
            .1
            .contains("voxtype config set text.lard_disfluency false"));

        // Installed and English: the field goes away again.
        cfg.text.lard_model_path = Some(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(crate::setup::lard::SOURCE_TREE_PATH),
        );
        assert_eq!(notices(&cfg), []);
    }

    /// The declared dictation language is an open choice that only takes
    /// language codes, and the panel is told when it is not what cleanup
    /// uses.
    #[test]
    fn text_language_is_a_language_code_and_reports_being_overridden() {
        let spec = CONFIG_KEYS
            .iter()
            .find(|s| s.key == "text.language")
            .expect("text.language is settable");
        assert_eq!(spec.section, "Text cleanup");
        assert!(matches!(spec.ty, KeyType::Enum { open: true, .. }));
        assert!(spec.restart_required);
        assert_eq!(spec.engine, None, "one key for every engine");

        let valid = |raw: &str| match validate_value(spec, raw) {
            Ok(TypedValue::Str(value)) => Some(value),
            _ => None,
        };
        assert_eq!(valid("auto").as_deref(), Some("auto"));
        assert_eq!(valid("en").as_deref(), Some("en"));
        assert_eq!(valid("EN").as_deref(), Some("en"));
        assert_eq!(valid(" en-US ").as_deref(), Some("en-US"));
        assert_eq!(valid("pt_BR").as_deref(), Some("pt_BR"));
        assert_eq!(valid("yue").as_deref(), Some("yue"));
        for bad in ["english", "e", "en us", "", "en,fr"] {
            assert_eq!(valid(bad), None, "{bad:?}");
        }

        let cfg = Config::default();
        assert_eq!(resolve("text.language", &cfg), Some(json!("auto")));
        assert_eq!(key_notice(spec, &cfg), None);

        // Declared and in effect: nothing to say.
        let mut cfg = Config::default();
        cfg.set_model_for(
            crate::config::TranscriptionEngine::Parakeet,
            "parakeet-tdt-0.6b-v3",
        );
        cfg.text.language = "en".into();
        assert_eq!(resolve("text.language", &cfg), Some(json!("en")));
        assert_eq!(key_notice(spec, &cfg), None);

        // Declared and overridden: the row says by what.
        let mut cfg = Config::default();
        cfg.whisper.language = LanguageConfig::Single("fr".into());
        cfg.text.language = "en".into();
        assert_eq!(
            key_notice(spec, &cfg).as_deref(),
            Some(
                "text.language is en, but text cleanup treats dictation as fr: \
                 whisper.language is fr, and the engine's language wins"
            )
        );
    }

    #[test]
    fn get_all_json_covers_every_scalar_key() {
        let cfg = Config::default();
        let all = get_all_json(&cfg);
        let o = all.as_object().unwrap();
        for s in scalar_keys() {
            assert!(
                o.contains_key(s.key),
                "missing {} in config get --json",
                s.key
            );
        }
        assert!(o.contains_key(REPLACEMENTS_TABLE));
    }

    #[test]
    fn uncompiled_engine_keys_report_compiled_false() {
        // On a default build the ONNX engines are absent, so their keys must
        // advertise that rather than pretending to work.
        for s in scalar_keys() {
            let Some(feature) = s.requires_feature else {
                continue;
            };
            assert_eq!(s.compiled(), feature_compiled(feature), "{}", s.key);
        }
    }

    /// Fields `config set` deliberately doesn't reach. Everything else a
    /// config struct can hold as a scalar needs a [`KeySpec`], or the
    /// "reaches every setting" promise quietly stops being true.
    const NOT_SETTABLE: &[&str] = &[
        // Deprecated aliases, still read for old configs.
        "whisper.backend",
        "whisper.eager_overlap_secs",
        "output.wtype_delay_ms",
        // Deprecated per-engine copies of the shared [streaming] table.
        "whisper.streaming_interval_secs",
        "whisper.streaming_max_buffer_secs",
        "whisper.streaming_min_audio_secs",
        "whisper.streaming_min_speech_rms",
        "whisper.streaming_partial_min_words",
        "whisper.streaming_revision_mode",
        "whisper.streaming_type_partials",
        "openvino.streaming_interval_secs",
        "openvino.streaming_max_buffer_secs",
        "openvino.streaming_min_audio_secs",
        "openvino.streaming_min_speech_rms",
        "openvino.streaming_partial_min_words",
        "openvino.streaming_revision_mode",
        "openvino.streaming_type_partials",
        // [inference] is read by the native engine only and has no settings
        // rows yet: a hand edit.
        "inference.device",
        "inference.threads",
        "inference.gpu_release",
        "inference.gpu_idle_secs",
        // Lists, which need a hand edit.
        "soniox.terms",
    ];

    /// Tables of arbitrary keys, also a hand edit.
    const NOT_SETTABLE_TABLES: &[&str] = &["output.language_to_layout."];

    fn scalar_leaves(prefix: &str, v: &Json, out: &mut Vec<String>) {
        match v {
            Json::Object(m) => {
                for (k, v) in m {
                    let path = if prefix.is_empty() {
                        k.clone()
                    } else {
                        format!("{prefix}.{k}")
                    };
                    scalar_leaves(&path, v, out);
                }
            }
            Json::Array(_) => {}
            _ => out.push(prefix.to_string()),
        }
    }

    #[test]
    fn every_scalar_config_field_has_a_key() {
        // Materialize every optional table so its fields are visible.
        let mut src: String = [
            "parakeet",
            "moonshine",
            "sensevoice",
            "paraformer",
            "dolphin",
            "omnilingual",
            "cohere",
            "gguf",
            "tinyasr",
            "openvino",
            "soniox",
            "deepgram",
            "xai",
            "assemblyai",
            "voxtype-cloud",
        ]
        .iter()
        .map(|t| format!("[{t}]\nmodel = \"m\"\n"))
        .collect();
        src.push_str(
            "[elevenlabs]\n[streaming]\n[streaming_recovery]\n[eager]\n[output.post_process]\ncommand = \"cat\"\n\
             [inference]\ndevice = \"cpu\"\nthreads = 1\ngpu_release = \"idle\"\n",
        );
        let cfg: Config = toml::from_str(&src).expect("materialized config parses");

        let mut leaves = Vec::new();
        scalar_leaves("", &serde_json::to_value(&cfg).unwrap(), &mut leaves);
        let keys: std::collections::HashSet<&str> = scalar_keys().map(|s| s.key).collect();
        let missing: Vec<_> = leaves
            .iter()
            .filter(|l| !keys.contains(l.as_str()))
            .filter(|l| !NOT_SETTABLE.contains(&l.as_str()))
            .filter(|l| !NOT_SETTABLE_TABLES.iter().any(|t| l.starts_with(t)))
            .collect();
        assert!(
            missing.is_empty(),
            "config fields with no schema key: {missing:?}"
        );
    }

    #[test]
    fn unset_soniox_model_resolves_to_the_model_for_the_mode() {
        let mut cfg = Config::default();
        assert_eq!(resolve("soniox.model", &cfg), Some(json!("stt-rt-v6")));

        cfg.soniox = Some(crate::config::SonioxConfig {
            async_api: true,
            ..Default::default()
        });
        assert_eq!(resolve("soniox.model", &cfg), Some(json!("stt-async-v6")));

        cfg.soniox = Some(crate::config::SonioxConfig {
            model: Some("stt-rt-preview".into()),
            ..Default::default()
        });
        assert_eq!(resolve("soniox.model", &cfg), Some(json!("stt-rt-preview")));
    }

    #[test]
    fn warm_mic_and_pre_roll_schema_round_trip() {
        let warm = CONFIG_KEYS
            .iter()
            .find(|s| s.key == "audio.warm_mic_secs")
            .expect("audio.warm_mic_secs key");
        assert!(matches!(warm.ty, KeyType::Int { min: 0, max: 120 }));
        assert!(validate_value(warm, "0").is_ok());
        assert!(validate_value(warm, "30").is_ok());
        assert!(validate_value(warm, "120").is_ok());
        assert!(validate_value(warm, "121").is_err());

        let pre_roll = CONFIG_KEYS
            .iter()
            .find(|s| s.key == "audio.pre_roll_ms")
            .expect("audio.pre_roll_ms key");
        assert!(matches!(pre_roll.ty, KeyType::Int { min: 0, max: 2000 }));
        assert!(validate_value(pre_roll, "0").is_ok());
        assert!(validate_value(pre_roll, "250").is_ok());
        assert!(validate_value(pre_roll, "2000").is_ok());
        assert!(validate_value(pre_roll, "2001").is_err());

        let mut cfg = Config::default();
        assert_eq!(resolve("audio.warm_mic_secs", &cfg), Some(json!(0)));
        assert_eq!(resolve("audio.pre_roll_ms", &cfg), Some(json!(250)));

        cfg.audio.warm_mic_secs = 45;
        cfg.audio.pre_roll_ms = 400;
        assert_eq!(resolve("audio.warm_mic_secs", &cfg), Some(json!(45)));
        assert_eq!(resolve("audio.pre_roll_ms", &cfg), Some(json!(400)));
    }

    #[test]
    fn eager_schema_keys_round_trip_and_fall_back_to_whisper() {
        let mut legacy = Config::default();
        legacy.whisper.eager_processing = true;
        legacy.whisper.eager_chunk_secs = 3.5;
        assert_eq!(resolve("eager.enabled", &legacy), Some(json!(true)));
        assert_eq!(resolve("eager.chunk_secs", &legacy), Some(json!(3.5)));

        let (_dir, path) = temp_config();
        let written = crate::config_set::set_key(path.clone(), "eager.enabled", "true").unwrap();
        assert_eq!(written.value.to_json(), json!(true));
        let written_secs =
            crate::config_set::set_key(path.clone(), "eager.chunk_secs", "4.5").unwrap();
        assert_eq!(written_secs.value.to_json(), json!(4.5));

        let contents = std::fs::read_to_string(&path).unwrap();
        let reloaded = crate::config::parse::parse_config_with_defaults(&contents).unwrap();
        assert_eq!(resolve("eager.enabled", &reloaded), Some(json!(true)));
        assert_eq!(resolve("eager.chunk_secs", &reloaded), Some(json!(4.5)));
    }

    #[test]
    fn unload_after_idle_secs_schema_round_trips_and_reads_top_level_alias() {
        let alias =
            crate::config::parse::parse_config_with_defaults("unload_after_idle_secs = 900\n")
                .unwrap();
        assert_eq!(
            resolve("inference.unload_after_idle_secs", &alias),
            Some(json!(900))
        );

        let (_dir, path) = temp_config();
        let written =
            crate::config_set::set_key(path.clone(), "inference.unload_after_idle_secs", "600")
                .unwrap();
        assert_eq!(written.value.to_json(), json!(600));

        let contents = std::fs::read_to_string(&path).unwrap();
        let reloaded = crate::config::parse::parse_config_with_defaults(&contents).unwrap();
        assert_eq!(
            resolve("inference.unload_after_idle_secs", &reloaded),
            Some(json!(600))
        );
    }

    #[test]
    fn cohere_language_schema_choices_match_cohere_languages() {
        let spec = scalar_keys()
            .find(|s| s.key == "cohere.language")
            .expect("cohere.language key");
        let KeyType::Enum { choices, open } = spec.ty else {
            panic!(
                "expected closed enum for cohere.language, got {:?}",
                spec.ty
            );
        };
        assert!(!open);
        assert_eq!(choices[0], "auto");
        assert_eq!(&choices[1..], crate::config::COHERE_LANGUAGES);
        for supported in ["auto", "el", "pl", "vi"] {
            assert!(
                validate_value(spec, supported).is_ok(),
                "expected '{supported}' to be accepted for cohere.language"
            );
        }
        for unsupported in ["hi", "ru", "tr"] {
            assert!(
                validate_value(spec, unsupported).is_err(),
                "expected '{unsupported}' to be rejected for cohere.language"
            );
        }
    }

    #[test]
    fn whisper_flash_attention_defaults_to_false_in_schema_and_empty_config() {
        assert_eq!(
            resolve("whisper.flash_attention", &Config::default()),
            Some(json!(false))
        );
        let parsed = crate::config::parse::parse_config_with_defaults("").unwrap();
        assert!(!parsed.whisper.flash_attention);
        assert_eq!(
            resolve("whisper.flash_attention", &parsed),
            Some(json!(false))
        );
    }
}
