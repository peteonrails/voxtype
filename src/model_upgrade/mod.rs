//! Model upgrade & 1.x-to-2.0 migration offers.
//!
//! Everything a frontend shows about an upgrade comes from [`UpgradeStatus`],
//! which is a pure function of the configured engine/model (including
//! `[dictation] local_engine` and `[profiles.*]`), the backends this binary
//! supports, the models on disk and the state file. The tray, the Omarchy
//! Settings panel, Waybar, `voxtype doctor`, and `voxtype setup migrate` all
//! read that one object so no surface decides on its own.
//!
//! Old model files on disk are NEVER deleted automatically during startup,
//! `doctor`, or config/download migration. Removal happens only on explicit
//! `voxtype setup migrate --cleanup` with user confirmation.

pub mod migrate;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{Config, DictationSource, TranscriptionEngine};
use crate::model_selection::{is_gguf, BackendCapabilities};

/// Version of the status object shape. Bump only on a breaking change.
pub const SCHEMA: u32 = 1;

/// Offer id for switching to Parakeet Ultra.
pub const OFFER_ULTRA: &str = "parakeet-ultra";
/// Offer id for migrating/redownloading the closest 2.0 GGUF/Whisper equivalent.
pub const OFFER_FORMAT: &str = "format-gguf";

/// The release that removed ONNX Runtime and deprecated GGML quantizations.
pub const ONNX_REMOVAL_VERSION: &str = "2.0";

pub const ULTRA_MODEL: &str = "parakeet-ultra-Q8_0.gguf";
const PARAKEET_V3_GGUF: &str = "parakeet-tdt-0.6b-v3-Q8_0.gguf";
const NEMOTRON_STREAMING_GGUF: &str = "nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf";
const COHERE_Q4_GGUF: &str = "cohere-transcribe-03-2026-Q4_K_M.gguf";
const COHERE_Q8_GGUF: &str = "cohere-transcribe-03-2026-Q8_0.gguf";
const COHERE_2_Q8_GGUF: &str = "cohere-transcribe-2.0-Q8_0.gguf";
const COHERE_2_NANO_GGUF: &str = "cohere-transcribe-2.0-nano-Q8_0.gguf";
const MOONSHINE_TINY_GGUF: &str = "moonshine-tiny-Q8_0.gguf";
const MOONSHINE_BASE_GGUF: &str = "moonshine-base-Q8_0.gguf";
const MOONSHINE_BASE_JA_GGUF: &str = "moonshine-base-ja-Q8_0.gguf";
const QWEN3_06B_Q4_GGUF: &str = "qwen3-asr-0.6b-Q4_K_M.gguf";
const SENSEVOICE_SMALL_GGUF: &str = "SenseVoiceSmall-Q8_0.gguf";
const PARAFORMER_EN_GGUF: &str = "paraformer-en-Q8_0.gguf";
const PARAFORMER_ZH_GGUF: &str = "paraformer-zh-Q8_0.gguf";
const DOLPHIN_BASE_GGUF: &str = "dolphin-base-Q8_0.gguf";
const OMNILINGUAL_300M_GGUF: &str = "omnilingual-300m-Q8_0.gguf";

/// All retired 1.x ONNX model directory names per engine, used to detect
/// orphan 1.x directories in `models_dir` even after `config.toml` has been
/// updated.
const LEGACY_ONNX_MODEL_DIRS: &[(&str, &str)] = &[
    ("parakeet", "parakeet-tdt-0.6b-v3"),
    ("parakeet", "parakeet-tdt-0.6b-v3-int8"),
    ("parakeet", "parakeet-tdt-0.6b-v2"),
    ("parakeet", "parakeet-tdt-0.6b-v2-int8"),
    ("parakeet", "parakeet-unified-en-0.6b"),
    ("parakeet", "parakeet-ctc-0.6b"),
    ("cohere", "cohere-transcribe-q4f16"),
    ("cohere", "cohere-transcribe-q4"),
    ("cohere", "cohere-transcribe-int8"),
    ("cohere", "cohere-transcribe-fp16"),
    ("moonshine", "moonshine-tiny"),
    ("moonshine", "moonshine-base"),
    ("moonshine", "moonshine-base-ja"),
    ("moonshine", "moonshine-base-zh"),
    ("moonshine", "moonshine-tiny-ko"),
    ("moonshine", "moonshine-tiny-ar"),
    ("sensevoice", "sensevoice-small"),
    ("sensevoice", "sensevoice-small-fp32"),
    ("paraformer", "paraformer-en"),
    ("paraformer", "paraformer-zh"),
    ("dolphin", "dolphin-base"),
    ("omnilingual", "omnilingual-300m"),
    ("omnilingual", "omnilingual-large"),
];

/// The state file's name inside [`Config::state_dir`].
const STATE_FILE: &str = "model_upgrade.json";

/// What the status JSON reports under `model_upgrade`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpgradeStatus {
    pub schema: u32,
    pub current: CurrentModel,
    pub offers: Vec<Offer>,
    pub removal_notice: Option<RemovalNotice>,
    pub cleanup: Option<Cleanup>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profile_offers: Vec<ProfileUpgradeOffer>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models_dir_artifacts: Vec<LegacyDiskArtifact>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurrentModel {
    pub engine: String,
    pub model: String,
    /// `onnx`, `gguf`, `ggml`, `ggml-deprecated`, `openvino`, or `remote`.
    pub format: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub id: String,
    /// `model` for a different checkpoint, `format` for the closest 2.0 equivalent.
    pub kind: String,
    pub engine: String,
    pub model: String,
    pub title: String,
    pub detail: String,
    /// Bytes still to download; 0 when the file is already on disk.
    pub download_bytes: u64,
    pub recommended: bool,
    pub declined: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileUpgradeOffer {
    pub profile: String,
    pub current: CurrentModel,
    pub offers: Vec<Offer>,
    pub removal_notice: Option<RemovalNotice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyDiskArtifact {
    /// `onnx_model`, `deprecated_whisper_quant`, `openvino_model`, `utility_onnx`,
    /// or `legacy_utility_gguf`.
    pub kind: String,
    pub engine: String,
    pub name: String,
    pub path: PathBuf,
    pub bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_engine: Option<String>,
    pub target_model: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemovalNotice {
    pub version: String,
    pub message: String,
    pub pin_command: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cleanup {
    /// The model the user switched away from, or the first one to remove
    /// when that is already gone. Kept for clients that show one name.
    pub model: String,
    /// Total size of every item in `models`.
    pub bytes: u64,
    /// Every legacy artifact `setup migrate --cleanup` removes from `models_dir`.
    #[serde(default)]
    pub models: Vec<String>,
}

impl UpgradeStatus {
    pub fn offer(&self, id: &str) -> Option<&Offer> {
        self.offers.iter().find(|offer| offer.id == id)
    }

    pub fn profile_offer(&self, profile: &str, id: &str) -> Option<&Offer> {
        self.profile_offers
            .iter()
            .find(|p| p.profile == profile)
            .and_then(|p| p.offers.iter().find(|o| o.id == id))
    }

    /// Whether the status JSON should carry this object at all. Nothing to
    /// show means `null`, so a frontend hides every upgrade surface.
    pub fn has_anything(&self) -> bool {
        !self.offers.is_empty()
            || self.removal_notice.is_some()
            || self.cleanup.is_some()
            || !self.profile_offers.is_empty()
            || !self.models_dir_artifacts.is_empty()
    }

    /// An offer the user has not declined. Drives the tooltip line.
    pub fn has_open_offer(&self) -> bool {
        self.offers.iter().any(|offer| !offer.declined)
            || self
                .profile_offers
                .iter()
                .any(|p| p.offers.iter().any(|o| !o.declined))
    }
}

// ---------------------------------------------------------------- state file

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpgradeState {
    #[serde(default)]
    pub declined: Vec<Decline>,
    #[serde(default)]
    pub accepted: Option<Accepted>,
}

/// A "keep current model" answer for one offer while on one model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decline {
    pub id: String,
    /// The model that was configured when the offer was declined.
    pub from_model: String,
    /// The voxtype version that recorded the decline.
    pub version: String,
}

/// The most recent accepted switch, kept so the old files can be removed
/// once the new model has proven itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Accepted {
    pub id: String,
    pub engine: String,
    pub model: String,
    pub previous_engine: String,
    pub previous_model: String,
    pub version: String,
    /// Set by the daemon after its first successful transcription with
    /// `model`. Cleanup is only offered after that.
    #[serde(default)]
    pub first_success: bool,
    /// Set once `voxtype setup migrate --cleanup` removed the previous files.
    #[serde(default)]
    pub cleaned: bool,
}

impl UpgradeState {
    pub fn is_declined(&self, id: &str, from_model: &str) -> bool {
        self.declined
            .iter()
            .any(|decline| decline.id == id && decline.from_model == from_model)
    }

    /// Load the state file. A missing or unreadable file is an empty state:
    /// the worst outcome is showing an offer the user declined again, which
    /// is better than hiding status output over a damaged file.
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|error| {
                tracing::warn!(path = %path.display(), %error, "Ignoring unreadable model upgrade state");
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    /// Write atomically so a reader never sees a half-written file.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let parent = path
            .parent()
            .ok_or_else(|| std::io::Error::other("state path has no parent directory"))?;
        std::fs::create_dir_all(parent)?;
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text + "\n")?;
        std::fs::rename(&tmp, path)
    }
}

/// `~/.local/state/voxtype/model_upgrade.json`.
pub fn state_path() -> PathBuf {
    Config::state_dir().join(STATE_FILE)
}

// ------------------------------------------------------------ offer table

/// Everything the offer table depends on. Kept explicit so tests can cover
/// every row, and every feature combination, without touching the host.
pub struct Inputs<'a> {
    pub engine: &'a str,
    pub model: &'a str,
    /// `[parakeet] streaming`; retained for caller compatibility.
    pub streaming: bool,
    pub capabilities: BackendCapabilities,
    /// Retained for caller compatibility; GGUF runs natively in-process.
    pub gguf_worker: bool,
    pub models_dir: &'a Path,
    pub state: &'a UpgradeState,
}

impl<'a> Inputs<'a> {
    pub fn for_config(config: &'a Config, models_dir: &'a Path, state: &'a UpgradeState) -> Self {
        Self {
            engine: config.engine.name(),
            model: config.model_name(),
            streaming: config.engine == TranscriptionEngine::Parakeet
                && config
                    .parakeet
                    .as_ref()
                    .is_some_and(|p| p.streaming.is_enabled()),
            capabilities: BackendCapabilities::compiled(),
            gguf_worker: gguf_worker_available(),
            models_dir,
            state,
        }
    }
}

/// GGUF models run natively in-process via `voxasr`.
pub fn gguf_worker_available() -> bool {
    true
}

/// The capabilities an offer may rely on.
fn reachable(capabilities: BackendCapabilities, gguf_worker: bool) -> BackendCapabilities {
    BackendCapabilities {
        parakeet_gguf: capabilities.parakeet_gguf && gguf_worker,
        cohere_gguf: capabilities.cohere_gguf && gguf_worker,
        gguf: capabilities.gguf && gguf_worker,
        ..capabilities
    }
}

pub(crate) fn basename(model: &str) -> &str {
    Path::new(model)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(model)
}

/// Format of a configured `(engine, model)` pair.
pub fn model_format(engine: &str, model: &str) -> &'static str {
    match engine {
        "gguf" => "gguf",
        "parakeet" | "cohere" | "moonshine" | "sensevoice" | "paraformer" | "dolphin"
        | "omnilingual"
            if is_gguf(model) =>
        {
            "gguf"
        }
        "parakeet" | "cohere" | "moonshine" | "sensevoice" | "paraformer" | "dolphin"
        | "omnilingual" => "onnx",
        "whisper" => "ggml",
        "tinyasr" => "tzf",
        "openvino" => "openvino",
        _ => "remote",
    }
}

/// Check if a Whisper model in `models_dir` uses an unsupported ggml weight
/// type (`lmgg` header `ftype % 1000` outside [`NATIVE_WHISPER_FTYPES`]).
pub fn is_deprecated_whisper_quant(models_dir: &Path, model: &str) -> bool {
    if crate::transcribe::native::strip_deprecated_whisper_quant_name(model).is_some() {
        return true;
    }
    if let Ok(path) = crate::transcribe::whisper::resolve_model_path_in(models_dir, model) {
        if crate::transcribe::native::deprecated_whisper_quant_ftype(&path).is_some() {
            return true;
        }
    }
    false
}

/// Closest supported Whisper checkpoint in `setup::model::MODELS` (`F16` / `Q8_0`)
/// for a deprecated 1.x Whisper quant name or filename.
pub fn closest_supported_whisper_model(model: &str) -> &'static str {
    let stripped = crate::transcribe::native::strip_deprecated_whisper_quant_name(model)
        .unwrap_or_else(|| {
            let b = basename(model);
            b.strip_prefix("ggml-")
                .unwrap_or(b)
                .strip_suffix(".bin")
                .unwrap_or(b)
                .to_string()
        });
    let lower = stripped.to_ascii_lowercase();
    for candidate in crate::setup::model::valid_model_names() {
        if lower == *candidate {
            return candidate;
        }
    }
    // Check substring matches from most specific to least specific.
    for candidate in [
        "large-v3-turbo",
        "large-v3",
        "medium.en",
        "medium",
        "small.en",
        "small",
        "base.en",
        "base",
        "tiny.en",
        "tiny",
    ] {
        if lower.contains(candidate) {
            return candidate;
        }
    }
    if lower.ends_with(".en") {
        "base.en"
    } else {
        "base"
    }
}

/// Closest supported Whisper checkpoint for an OpenVINO model name (e.g. `base.en-int8`).
pub fn closest_whisper_for_openvino(model: &str) -> &'static str {
    let b = basename(model);
    let trimmed = b
        .strip_prefix("whisper-")
        .unwrap_or(b)
        .trim_end_matches("-int4")
        .trim_end_matches("-int8")
        .trim_end_matches("-fp16");
    closest_supported_whisper_model(trimmed)
}

#[derive(Debug, Clone)]
struct OfferTarget {
    id: &'static str,
    engine: &'static str,
    model: &'static str,
    recommended: bool,
    kind: &'static str,
}

/// Deterministic Section 4.2 target `(engine, model)` for any 1.x model or
/// deprecated Whisper quantization, usable purely without touching `models_dir`.
pub fn deterministic_migration_target(
    engine: &str,
    model: &str,
) -> Option<(&'static str, &'static str)> {
    let raw_fmt = model_format(engine, model);
    let is_deprecated_whisper = raw_fmt == "ggml"
        && crate::transcribe::native::strip_deprecated_whisper_quant_name(model).is_some();
    if raw_fmt != "onnx" && !is_deprecated_whisper && raw_fmt != "openvino" {
        return None;
    }
    let caps = BackendCapabilities::compiled();
    let targets = offer_targets_in(engine, model, false, caps, Path::new(""));
    targets.first().map(|t| (t.engine, t.model))
}

/// Deterministic Section 4.2 target offers for `(engine, model)`.
fn offer_targets_in(
    engine: &str,
    model: &str,
    _streaming: bool,
    capabilities: BackendCapabilities,
    models_dir: &Path,
) -> Vec<OfferTarget> {
    let name = basename(model);
    let lower = name.to_ascii_lowercase();
    match engine {
        "parakeet" => {
            if !capabilities.parakeet_gguf {
                return Vec::new();
            }
            if is_gguf(name) {
                if name.starts_with("parakeet-tdt-0.6b-v3") {
                    return vec![OfferTarget {
                        id: OFFER_ULTRA,
                        engine: "parakeet",
                        model: ULTRA_MODEL,
                        recommended: true,
                        kind: "model",
                    }];
                }
                return Vec::new();
            }
            match lower.as_str() {
                "parakeet-tdt-0.6b-v3" | "parakeet-tdt-0.6b-v3-int8" => vec![
                    OfferTarget {
                        id: OFFER_ULTRA,
                        engine: "parakeet",
                        model: ULTRA_MODEL,
                        recommended: true,
                        kind: "model",
                    },
                    OfferTarget {
                        id: OFFER_FORMAT,
                        engine: "parakeet",
                        model: PARAKEET_V3_GGUF,
                        recommended: false,
                        kind: "format",
                    },
                ],
                "parakeet-tdt-0.6b-v2" | "parakeet-tdt-0.6b-v2-int8" => vec![
                    OfferTarget {
                        id: OFFER_ULTRA,
                        engine: "parakeet",
                        model: ULTRA_MODEL,
                        recommended: true,
                        kind: "model",
                    },
                    OfferTarget {
                        id: OFFER_FORMAT,
                        engine: "parakeet",
                        model: PARAKEET_V3_GGUF,
                        recommended: false,
                        kind: "format",
                    },
                ],
                "parakeet-unified-en-0.6b" => {
                    let mut out = vec![OfferTarget {
                        id: OFFER_ULTRA,
                        engine: "parakeet",
                        model: ULTRA_MODEL,
                        recommended: true,
                        kind: "model",
                    }];
                    if capabilities.gguf {
                        out.push(OfferTarget {
                            id: "nemotron-streaming",
                            engine: "gguf",
                            model: NEMOTRON_STREAMING_GGUF,
                            recommended: false,
                            kind: "model",
                        });
                    }
                    out
                }
                _ => vec![OfferTarget {
                    id: OFFER_ULTRA,
                    engine: "parakeet",
                    model: ULTRA_MODEL,
                    recommended: true,
                    kind: "model",
                }],
            }
        }
        "cohere" if capabilities.cohere_gguf => {
            if is_gguf(name) {
                return Vec::new();
            }
            match lower.as_str() {
                "cohere-transcribe-fp16" => vec![
                    OfferTarget {
                        id: OFFER_FORMAT,
                        engine: "cohere",
                        model: COHERE_Q8_GGUF,
                        recommended: true,
                        kind: "format",
                    },
                    OfferTarget {
                        id: "cohere-2.0",
                        engine: "cohere",
                        model: COHERE_2_Q8_GGUF,
                        recommended: false,
                        kind: "model",
                    },
                ],
                _ => vec![
                    OfferTarget {
                        id: OFFER_FORMAT,
                        engine: "cohere",
                        model: COHERE_Q4_GGUF,
                        recommended: true,
                        kind: "format",
                    },
                    OfferTarget {
                        id: "cohere-q8",
                        engine: "cohere",
                        model: COHERE_Q8_GGUF,
                        recommended: false,
                        kind: "format",
                    },
                    OfferTarget {
                        id: "cohere-2.0",
                        engine: "cohere",
                        model: COHERE_2_Q8_GGUF,
                        recommended: false,
                        kind: "model",
                    },
                ],
            }
        }
        "moonshine" if capabilities.gguf && !is_gguf(name) => match lower.as_str() {
            "tiny" | "moonshine-tiny" => vec![OfferTarget {
                id: OFFER_FORMAT,
                engine: "gguf",
                model: MOONSHINE_TINY_GGUF,
                recommended: true,
                kind: "format",
            }],
            "base-ja" | "moonshine-base-ja" => vec![OfferTarget {
                id: OFFER_FORMAT,
                engine: "gguf",
                model: MOONSHINE_BASE_JA_GGUF,
                recommended: true,
                kind: "format",
            }],
            "base-zh" | "moonshine-base-zh" => vec![
                OfferTarget {
                    id: OFFER_FORMAT,
                    engine: "gguf",
                    model: QWEN3_06B_Q4_GGUF,
                    recommended: true,
                    kind: "model",
                },
                OfferTarget {
                    id: "paraformer-zh",
                    engine: "gguf",
                    model: PARAFORMER_ZH_GGUF,
                    recommended: false,
                    kind: "model",
                },
            ],
            "tiny-ko" | "moonshine-tiny-ko" => vec![OfferTarget {
                id: OFFER_FORMAT,
                engine: "gguf",
                model: SENSEVOICE_SMALL_GGUF,
                recommended: true,
                kind: "model",
            }],
            "tiny-ar" | "moonshine-tiny-ar" => {
                let mut out = vec![OfferTarget {
                    id: OFFER_FORMAT,
                    engine: "gguf",
                    model: QWEN3_06B_Q4_GGUF,
                    recommended: true,
                    kind: "model",
                }];
                if capabilities.cohere_gguf {
                    out.push(OfferTarget {
                        id: "cohere-nano",
                        engine: "cohere",
                        model: COHERE_2_NANO_GGUF,
                        recommended: false,
                        kind: "model",
                    });
                }
                out
            }
            _ => vec![OfferTarget {
                id: OFFER_FORMAT,
                engine: "gguf",
                model: MOONSHINE_BASE_GGUF,
                recommended: true,
                kind: "format",
            }],
        },
        "sensevoice" if capabilities.gguf && !is_gguf(name) => vec![OfferTarget {
            id: OFFER_FORMAT,
            engine: "gguf",
            model: SENSEVOICE_SMALL_GGUF,
            recommended: true,
            kind: "format",
        }],
        "paraformer" if capabilities.gguf && !is_gguf(name) => match lower.as_str() {
            "en" | "paraformer-en" => vec![OfferTarget {
                id: OFFER_FORMAT,
                engine: "gguf",
                model: PARAFORMER_EN_GGUF,
                recommended: true,
                kind: "format",
            }],
            _ => vec![OfferTarget {
                id: OFFER_FORMAT,
                engine: "gguf",
                model: PARAFORMER_ZH_GGUF,
                recommended: true,
                kind: "format",
            }],
        },
        "dolphin" if capabilities.gguf && !is_gguf(name) => vec![OfferTarget {
            id: OFFER_FORMAT,
            engine: "gguf",
            model: DOLPHIN_BASE_GGUF,
            recommended: true,
            kind: "format",
        }],
        "omnilingual" if capabilities.gguf && !is_gguf(name) => vec![OfferTarget {
            id: OFFER_FORMAT,
            engine: "gguf",
            model: OMNILINGUAL_300M_GGUF,
            recommended: true,
            kind: "format",
        }],
        "openvino" if !cfg!(feature = "openvino-whisper") => vec![OfferTarget {
            id: OFFER_FORMAT,
            engine: "whisper",
            model: closest_whisper_for_openvino(model),
            recommended: true,
            kind: "format",
        }],
        "whisper" if is_deprecated_whisper_quant(models_dir, model) => {
            let whisper_target = closest_supported_whisper_model(model);
            let mut out = Vec::new();
            if capabilities.parakeet_gguf {
                out.push(OfferTarget {
                    id: OFFER_ULTRA,
                    engine: "parakeet",
                    model: ULTRA_MODEL,
                    recommended: true,
                    kind: "model",
                });
            }
            out.push(OfferTarget {
                id: OFFER_FORMAT,
                engine: "whisper",
                model: whisper_target,
                recommended: !capabilities.parakeet_gguf,
                kind: "format",
            });
            out
        }
        _ => Vec::new(),
    }
}

fn target_downloadable_exists(target: &OfferTarget) -> bool {
    if target.engine == "whisper" {
        crate::setup::model::is_valid_model(target.model)
    } else {
        crate::setup::model::find_gguf_model(target.model).is_some()
    }
}

fn offer_copy(
    target: &OfferTarget,
    current_engine: &str,
    current_model: &str,
    downloaded: bool,
) -> (String, String) {
    if target.id == OFFER_ULTRA {
        let detail = if current_engine == "whisper" {
            format!(
                "{} uses a deprecated 1.x Whisper quantization. Switch to Parakeet Ultra (GGUF) for fast native 2.0 inference.",
                basename(current_model)
            )
        } else if basename(current_model).starts_with("parakeet-tdt-0.6b-v2") {
            "Parakeet Ultra covers English and 24 more European languages, with automatic language detection.".to_string()
        } else if basename(current_model) == "parakeet-unified-en-0.6b" {
            "Parakeet ONNX streaming was removed in voxtype 2.0. Parakeet Ultra runs natively in GGUF.".to_string()
        } else {
            "Parakeet Ultra covers the same 25 European languages as Parakeet v3.".to_string()
        };
        return ("Parakeet Ultra is now available".to_string(), detail);
    }

    let action = if downloaded { "Switch" } else { "Migrate" };
    let title = if target.engine == "whisper" {
        format!("Switch to Whisper {}", target.model)
    } else {
        "Migrate to 2.0 GGUF model".to_string()
    };
    let detail = if current_engine == "whisper" {
        format!(
            "{} uses an unsupported Whisper ggml quantization. {action} to standard Whisper {} for voxtype 2.0.",
            basename(current_model),
            target.model
        )
    } else if current_engine == "openvino" {
        format!(
            "OpenVINO is unavailable in this build. {action} {} to standard Whisper {}.",
            basename(current_model),
            target.model
        )
    } else {
        format!(
            "{action} {} (ONNX) to 2.0 native GGUF ({}).",
            basename(current_model),
            target.model
        )
    };
    (title, detail)
}

/// Target `[gguf].language` when migrating from a 1.x engine to `gguf`, if
/// the 1.x model or config dictates a specific language.
pub fn migration_target_language(
    previous_engine: &str,
    previous_model: &str,
    target_engine: &str,
    _target_model: &str,
    config: &Config,
) -> Option<String> {
    if target_engine != "gguf" {
        return None;
    }
    let lower = basename(previous_model).to_ascii_lowercase();
    match previous_engine {
        "moonshine" => match lower.as_str() {
            "tiny" | "moonshine-tiny" | "base" | "moonshine-base" => Some("en".to_string()),
            "base-ja" | "moonshine-base-ja" => Some("ja".to_string()),
            "base-zh" | "moonshine-base-zh" => Some("zh".to_string()),
            "tiny-ko" | "moonshine-tiny-ko" => Some("ko".to_string()),
            "tiny-ar" | "moonshine-tiny-ar" => Some("ar".to_string()),
            _ => Some("en".to_string()),
        },
        "sensevoice" => Some(
            config
                .sensevoice
                .as_ref()
                .map(|s| s.language.as_str())
                .filter(|l| matches!(*l, "auto" | "zh" | "yue" | "en" | "ja" | "ko"))
                .unwrap_or("auto")
                .to_string(),
        ),
        "paraformer" => match lower.as_str() {
            "en" | "paraformer-en" => Some("en".to_string()),
            _ => Some("zh".to_string()),
        },
        _ => None,
    }
}

/// Bytes still to download for a catalog model, 0 when it is already present.
fn download_bytes(models_dir: &Path, engine: &str, model: &str) -> u64 {
    if crate::model_catalog::model_health_in(models_dir, engine, model)
        == crate::model_catalog::ModelHealth::Present
    {
        return 0;
    }
    if engine == "whisper" {
        return crate::setup::model::whisper_model_size_mb(model)
            .map_or(0, |mb| u64::from(mb) * 1_000_000);
    }
    crate::setup::model::find_gguf_model(model)
        .map(|entry| entry.size)
        .unwrap_or(0)
}

/// Where a model lives on disk: a file for GGUF/Whisper, a directory for ONNX.
pub(crate) fn model_location(models_dir: &Path, engine: &str, model: &str) -> PathBuf {
    if is_gguf(model) {
        crate::model_selection::model_path_in(models_dir, model)
    } else if engine == "whisper" {
        let p = Path::new(model);
        if p.is_absolute() || model.contains('/') {
            p.to_path_buf()
        } else {
            models_dir.join(crate::transcribe::whisper::get_model_filename(model))
        }
    } else {
        models_dir.join(crate::model_catalog::model_dir_name(engine, model))
    }
}

/// Resolve a model's files for deletion, refusing anything that is not a
/// plain entry directly inside the models directory. A symlink is refused
/// rather than followed, so cleanup can never reach outside the directory.
pub(crate) fn contained_model_path(models_dir: &Path, path: &Path) -> Result<PathBuf, String> {
    let name = path
        .file_name()
        .filter(|name| !matches!(name.to_str(), Some("." | "..") | None))
        .ok_or_else(|| format!("{} does not name a model", path.display()))?;
    let meta =
        std::fs::symlink_metadata(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "{} is a symbolic link; voxtype only removes model files it downloaded",
            path.display()
        ));
    }
    let root = models_dir
        .canonicalize()
        .map_err(|error| format!("{}: {error}", models_dir.display()))?;
    let parent = path
        .parent()
        .ok_or_else(|| format!("{} has no parent directory", path.display()))?
        .canonicalize()
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if parent != root {
        return Err(format!(
            "{} is outside the models directory {}",
            path.display(),
            root.display()
        ));
    }
    Ok(root.join(name))
}

/// Total size of a file or directory tree, not following symlinks.
pub(crate) fn disk_usage(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if !meta.is_dir() {
        return meta.len();
    }
    std::fs::read_dir(path)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| disk_usage(&entry.path()))
                .sum()
        })
        .unwrap_or(0)
}

/// Engines that carry GGUF equivalents directly in their own table (`parakeet`, `cohere`).
pub fn has_gguf_successors(engine: &str) -> bool {
    matches!(engine, "parakeet" | "cohere")
}

/// Whether a model-list row is a legacy 1.x model (retired ONNX or deprecated Whisper quant).
pub fn is_legacy_model(engine: &str, model: &str) -> bool {
    model_format(engine, model) == "onnx"
        || (engine == "whisper"
            && crate::transcribe::native::strip_deprecated_whisper_quant_name(model).is_some())
}

/// Scan `models_dir` for leftover 1.x ONNX models, deprecated Whisper quant `.bin`
/// files, OpenVINO dirs, and utility ONNX / legacy utility GGUF files.
/// Never follows symlinks or deletes anything.
pub fn scan_models_dir_legacy(models_dir: &Path) -> Vec<LegacyDiskArtifact> {
    let mut found = Vec::new();
    let mut seen_paths = BTreeSet::new();
    let Ok(entries) = std::fs::read_dir(models_dir) else {
        return found;
    };
    let mut sorted: Vec<_> = entries.flatten().collect();
    sorted.sort_by_key(|e| e.file_name());

    for entry in sorted {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let bytes = disk_usage(&path);

        // 1. Utility ONNX & legacy utility GGUF names
        if name == "gtcrn_simple.onnx" && meta.is_file() {
            seen_paths.insert(path.clone());
            found.push(LegacyDiskArtifact {
                kind: "utility_onnx".to_string(),
                engine: "utility".to_string(),
                name,
                path,
                bytes,
                target_engine: None,
                target_model: "gtcrn_simple.gguf".to_string(),
            });
            continue;
        }
        if (name == "xlm-roberta_punctuation_fullstop_truecase"
            || (name.starts_with("xlm-roberta") && name.contains("onnx")))
            || name == "xlm-roberta-punctuation-fullstop-truecase.gguf"
        {
            let kind = if name.ends_with(".gguf") {
                "legacy_utility_gguf"
            } else {
                "utility_onnx"
            };
            seen_paths.insert(path.clone());
            found.push(LegacyDiskArtifact {
                kind: kind.to_string(),
                engine: "utility".to_string(),
                name,
                path,
                bytes,
                target_engine: None,
                target_model: "xlm-roberta-punctuation-fullstop-truecase-Q8_0.gguf".to_string(),
            });
            continue;
        }
        if (name.starts_with("ecapa") && name.ends_with(".onnx"))
            || name == "spkrec-ecapa-voxceleb-F16.gguf"
        {
            let kind = if name.ends_with(".gguf") {
                "legacy_utility_gguf"
            } else {
                "utility_onnx"
            };
            seen_paths.insert(path.clone());
            found.push(LegacyDiskArtifact {
                kind: kind.to_string(),
                engine: "utility".to_string(),
                name,
                path,
                bytes,
                target_engine: None,
                target_model: "ecapa-tdnn-f16.gguf".to_string(),
            });
            continue;
        }

        // 2. Deprecated Whisper `.bin` quantizations (and preserved `.1x-deprecated` backups)
        if meta.is_file() && (name.ends_with(".bin") || name.contains(".bin.1x-deprecated")) {
            let suffix_deprecated =
                crate::transcribe::native::strip_deprecated_whisper_quant_name(&name).is_some();
            let ftype_deprecated =
                crate::transcribe::native::deprecated_whisper_quant_ftype(&path).is_some();
            let backup_deprecated = name.contains(".bin.1x-deprecated");
            if suffix_deprecated || ftype_deprecated || backup_deprecated {
                let target_hint_name = name.split(".1x-deprecated").next().unwrap_or(&name);
                let target = closest_supported_whisper_model(target_hint_name);
                seen_paths.insert(path.clone());
                found.push(LegacyDiskArtifact {
                    kind: "deprecated_whisper_quant".to_string(),
                    engine: "whisper".to_string(),
                    name,
                    path,
                    bytes,
                    target_engine: Some("whisper".to_string()),
                    target_model: target.to_string(),
                });
                continue;
            }
        }

        // 3. Retired 1.x ONNX model directories
        if meta.is_dir() {
            if let Some((eng, _)) = LEGACY_ONNX_MODEL_DIRS.iter().find(|(_, d)| *d == name) {
                let targets = offer_targets_in(
                    eng,
                    &name,
                    false,
                    BackendCapabilities::compiled(),
                    models_dir,
                );
                let (te, tm) = targets
                    .first()
                    .map(|t| (Some(t.engine.to_string()), t.model.to_string()))
                    .unwrap_or((Some("gguf".to_string()), ULTRA_MODEL.to_string()));
                seen_paths.insert(path.clone());
                found.push(LegacyDiskArtifact {
                    kind: "onnx_model".to_string(),
                    engine: (*eng).to_string(),
                    name,
                    path,
                    bytes,
                    target_engine: te,
                    target_model: tm,
                });
                continue;
            }
            // OpenVINO Whisper IR directories
            if !cfg!(feature = "openvino-whisper")
                && (name.ends_with("-int4") || name.ends_with("-int8") || name.ends_with("-fp16"))
                && (path.join("openvino_encoder_model.xml").exists()
                    || path.join("openvino_model.xml").exists())
            {
                let target = closest_whisper_for_openvino(&name);
                seen_paths.insert(path.clone());
                found.push(LegacyDiskArtifact {
                    kind: "openvino_model".to_string(),
                    engine: "openvino".to_string(),
                    name,
                    path,
                    bytes,
                    target_engine: Some("whisper".to_string()),
                    target_model: target.to_string(),
                });
            }
        }
    }
    found
}

fn is_valid_2_0_configured_model(engine: &str, model: &str, models_dir: &Path) -> bool {
    match model_format(engine, model) {
        "gguf" | "remote" => true,
        "ggml" => !is_deprecated_whisper_quant(models_dir, model),
        "openvino" => cfg!(feature = "openvino-whisper"),
        _ => false,
    }
}

/// What `setup migrate --cleanup` may delete:
/// 1. When an upgrade was accepted via `setup migrate --accept`: waits until
///    `first_success` is recorded, then offers every legacy ONNX model of that
///    engine plus the previous model.
/// 2. When no pending accepted record exists and the currently configured
///    model is a valid 2.0 model: scans `models_dir` for orphan 1.x artifacts
///    (ONNX directories, deprecated Whisper `.bin` quants, utility ONNX files)
///    so users who migrated manually or via `setup model` can still clean up
///    explicitly with `--cleanup`.
fn cleanup_candidate(
    inputs: &Inputs,
    disk_artifacts: &[LegacyDiskArtifact],
) -> Option<(Cleanup, Vec<PathBuf>)> {
    if let Some(accepted) = inputs.state.accepted.as_ref() {
        if !accepted.cleaned && accepted.model == inputs.model {
            if !accepted.first_success {
                return None;
            }
            let mut names: Vec<(String, String)> = Vec::new();
            if model_format(&accepted.previous_engine, &accepted.previous_model) == "onnx"
                || (accepted.previous_engine == "whisper"
                    && is_deprecated_whisper_quant(inputs.models_dir, &accepted.previous_model))
            {
                names.push((
                    accepted.previous_engine.clone(),
                    accepted.previous_model.clone(),
                ));
            }
            for &(eng, dir_name) in LEGACY_ONNX_MODEL_DIRS {
                if eng == accepted.engine {
                    names.push((eng.to_string(), dir_name.to_string()));
                }
            }
            let mut models = Vec::new();
            let mut paths: Vec<PathBuf> = Vec::new();
            let mut bytes = 0;
            for (engine, name) in names {
                if name == inputs.model {
                    continue;
                }
                let location = model_location(inputs.models_dir, &engine, &name);
                let Ok(path) = contained_model_path(inputs.models_dir, &location) else {
                    continue;
                };
                if paths.contains(&path) {
                    continue;
                }
                bytes += disk_usage(&path);
                models.push(name);
                paths.push(path);
            }
            for art in disk_artifacts {
                if !art.name.contains(".bin.1x-deprecated") {
                    continue;
                }
                let Ok(path) = contained_model_path(inputs.models_dir, &art.path) else {
                    continue;
                };
                if paths.contains(&path) {
                    continue;
                }
                bytes += disk_usage(&path);
                models.push(art.name.clone());
                paths.push(path);
            }
            if let Some(first) = models.first().cloned() {
                let model = if models.contains(&accepted.previous_model) {
                    accepted.previous_model.clone()
                } else {
                    first
                };
                return Some((
                    Cleanup {
                        model,
                        bytes,
                        models,
                    },
                    paths,
                ));
            }
            return None;
        }
        // If `accepted.cleaned` is true and the user manually switched later or
        // still has unrelated orphans, fall through only if not already cleaned
        // for the exact current model.
        if accepted.cleaned && accepted.model == inputs.model && disk_artifacts.is_empty() {
            return None;
        }
    }

    if !is_valid_2_0_configured_model(inputs.engine, inputs.model, inputs.models_dir) {
        return None;
    }

    let mut models = Vec::new();
    let mut paths = Vec::new();
    let mut bytes = 0;
    for art in disk_artifacts {
        let Ok(path) = contained_model_path(inputs.models_dir, &art.path) else {
            continue;
        };
        if paths.contains(&path) {
            continue;
        }
        bytes += disk_usage(&path);
        models.push(art.name.clone());
        paths.push(path);
    }
    let model = models.first()?.clone();
    Some((
        Cleanup {
            model,
            bytes,
            models,
        },
        paths,
    ))
}

fn removal_message_for(format: &str, model: &str, pin_command: &str) -> String {
    let base = basename(model);
    match format {
        "ggml-deprecated" => format!(
            "Support for unsupported Whisper quantization {base} was removed in voxtype {ONNX_REMOVAL_VERSION} - local dictation with this model will not run until you migrate to a supported Whisper or GGUF model, or downgrade to 1.4.x ({pin_command})."
        ),
        "openvino" => format!(
            "OpenVINO support for {base} is not enabled in this voxtype {ONNX_REMOVAL_VERSION} build - local dictation with this model will not run until you migrate to a Whisper or GGUF model, or downgrade to 1.4.x ({pin_command})."
        ),
        _ => format!(
            "Support for {base} (ONNX) was removed in voxtype {ONNX_REMOVAL_VERSION} - local dictation with this model will not run until you migrate to a 2.0 GGUF/Whisper model, or downgrade to 1.4.x ({pin_command})."
        ),
    }
}

fn build_offers_for(
    engine: &str,
    model: &str,
    streaming: bool,
    capabilities: BackendCapabilities,
    models_dir: &Path,
    state: &UpgradeState,
) -> (Vec<Offer>, Option<String>, &'static str) {
    let raw_format = model_format(engine, model);
    let deprecated_whisper = raw_format == "ggml" && is_deprecated_whisper_quant(models_dir, model);
    let effective_format = if deprecated_whisper {
        "ggml-deprecated"
    } else {
        raw_format
    };

    let targets = offer_targets_in(engine, model, streaming, capabilities, models_dir);
    let offers = targets
        .into_iter()
        .filter(target_downloadable_exists)
        .map(|target| {
            let bytes = download_bytes(models_dir, target.engine, target.model);
            let (title, detail) = offer_copy(&target, engine, model, bytes == 0);
            Offer {
                id: target.id.to_string(),
                kind: target.kind.to_string(),
                engine: target.engine.to_string(),
                model: target.model.to_string(),
                title,
                detail,
                download_bytes: bytes,
                recommended: target.recommended,
                declined: state.is_declined(target.id, model),
            }
        })
        .collect();

    let needs_notice = effective_format == "onnx"
        || effective_format == "ggml-deprecated"
        || (effective_format == "openvino" && !cfg!(feature = "openvino-whisper"));
    let notice_format = needs_notice.then_some(effective_format);
    (offers, notice_format.map(str::to_string), effective_format)
}

/// Compute the status object for one `(engine, model)` plus `models_dir` scan.
pub fn compute(inputs: &Inputs, pin_command: impl FnOnce() -> String) -> UpgradeStatus {
    let caps = reachable(inputs.capabilities, inputs.gguf_worker);
    let (offers, notice_fmt, format) = build_offers_for(
        inputs.engine,
        inputs.model,
        inputs.streaming,
        caps,
        inputs.models_dir,
        inputs.state,
    );

    let removal_notice = notice_fmt.map(|fmt| {
        let pin = pin_command();
        RemovalNotice {
            version: ONNX_REMOVAL_VERSION.to_string(),
            message: removal_message_for(&fmt, inputs.model, &pin),
            pin_command: pin,
        }
    });

    let models_dir_artifacts = scan_models_dir_legacy(inputs.models_dir);
    let cleanup = cleanup_candidate(inputs, &models_dir_artifacts).map(|(c, _)| c);

    UpgradeStatus {
        schema: SCHEMA,
        current: CurrentModel {
            engine: inputs.engine.to_string(),
            model: inputs.model.to_string(),
            format: format.to_string(),
        },
        offers,
        removal_notice,
        cleanup,
        profile_offers: Vec::new(),
        models_dir_artifacts,
    }
}

/// Resolve the effective `(engine, model)` for a named profile against `config`.
fn resolve_profile_engine_model(
    config: &Config,
    profile: &crate::config::Profile,
) -> (String, String) {
    let base_local = config.for_source(DictationSource::Local).ok();
    let mut engine = profile
        .engine
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(|e| match e.to_ascii_lowercase().as_str() {
            "local" => base_local
                .as_ref()
                .map(|c| c.engine.name().to_string())
                .unwrap_or_else(|| "whisper".to_string()),
            "cloud" => config
                .for_source(DictationSource::Cloud)
                .map(|c| c.engine.name().to_string())
                .unwrap_or_else(|_| config.engine.name().to_string()),
            "remote" => "whisper".to_string(),
            other => other.to_string(),
        })
        .unwrap_or_else(|| {
            if let Some(ref model) = profile.model {
                if is_gguf(model) {
                    if let Some(entry) = crate::setup::model::find_gguf_model(basename(model)) {
                        return entry.engine.to_string();
                    }
                }
            }
            config.engine.name().to_string()
        });

    let model = if let Some(ref m) = profile.model {
        m.clone()
    } else if let Ok(parsed) = engine.parse::<TranscriptionEngine>() {
        let mut probe = config.clone();
        probe.set_model_for(
            parsed,
            config.section(parsed).map(|s| s.model()).unwrap_or(""),
        );
        let m = probe
            .section(parsed)
            .map(|s| s.model().to_string())
            .unwrap_or_default();
        if m.is_empty() {
            engine = config.engine.name().to_string();
            config.model_name().to_string()
        } else {
            m
        }
    } else {
        String::new()
    };

    (engine, model)
}

/// Full config-aware status (inspects top-level `engine`, `[dictation] local_engine`,
/// all `[profiles.*]`, and `models_dir`).
pub fn status_for_config(config: &Config) -> UpgradeStatus {
    let models_dir = Config::models_dir();
    let state = UpgradeState::load(&state_path());
    status_for_config_in(config, &models_dir, &state, system_pin_command)
}

pub fn status_for_config_in(
    config: &Config,
    models_dir: &Path,
    state: &UpgradeState,
    pin_command: impl Fn() -> String,
) -> UpgradeStatus {
    let caps = BackendCapabilities::compiled();

    // When dictation.source == "cloud", config.engine is cloud, which would hide
    // a 1.x ONNX or deprecated Whisper quant in [dictation] local_engine!
    let primary_local = if config.dictation_source() == DictationSource::Cloud {
        config.for_source(DictationSource::Local).ok()
    } else {
        None
    };

    let mut status = if let Some(ref local_cfg) = primary_local {
        let local_inputs = Inputs::for_config(local_cfg, models_dir, state);
        let local_status = compute(&local_inputs, &pin_command);
        let pending_local_first_success = state
            .accepted
            .as_ref()
            .is_some_and(|a| !a.cleaned && !a.first_success && a.model == local_inputs.model);
        if !local_status.offers.is_empty()
            || local_status.removal_notice.is_some()
            || local_status.cleanup.is_some()
            || pending_local_first_success
        {
            local_status
        } else {
            compute(&Inputs::for_config(config, models_dir, state), &pin_command)
        }
    } else {
        compute(&Inputs::for_config(config, models_dir, state), &pin_command)
    };

    // Inspect all `[profiles.*]` deterministically.
    let mut profile_names: Vec<&String> = config.profiles.keys().collect();
    profile_names.sort();
    for prof_name in profile_names {
        let profile = &config.profiles[prof_name];
        let (eff_engine, eff_model) = resolve_profile_engine_model(config, profile);
        if eff_model.is_empty() {
            continue;
        }
        let streaming = eff_engine == "parakeet"
            && profile.streaming.unwrap_or_else(|| {
                config
                    .parakeet
                    .as_ref()
                    .is_some_and(|p| p.streaming.is_enabled())
            });
        let (offers, notice_fmt, format) =
            build_offers_for(&eff_engine, &eff_model, streaming, caps, models_dir, state);
        if offers.is_empty() && notice_fmt.is_none() {
            continue;
        }
        let removal_notice = notice_fmt.map(|fmt| {
            let pin = pin_command();
            RemovalNotice {
                version: ONNX_REMOVAL_VERSION.to_string(),
                message: removal_message_for(&fmt, &eff_model, &pin),
                pin_command: pin,
            }
        });
        status.profile_offers.push(ProfileUpgradeOffer {
            profile: prof_name.clone(),
            current: CurrentModel {
                engine: eff_engine,
                model: eff_model,
                format: format.to_string(),
            },
            offers,
            removal_notice,
        });
    }

    status
}

// ------------------------------------------------------- install method

/// Runs a command and returns its stdout when it exits successfully.
/// Injected so tests never run a real package manager.
pub trait CommandRunner {
    fn output(&self, program: &str, args: &[&str]) -> Option<String>;
}

pub struct SystemRunner;

impl CommandRunner for SystemRunner {
    fn output(&self, program: &str, args: &[&str]) -> Option<String> {
        let output = std::process::Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

/// How voxtype was installed, as far as pinning it is concerned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallMethod {
    Pacman(String),
    Dpkg(String),
    Rpm(String),
    Nix,
    Other,
}

impl InstallMethod {
    pub fn pin_command(&self) -> String {
        match self {
            InstallMethod::Pacman(package) => {
                format!("add IgnorePkg = {package} to /etc/pacman.conf")
            }
            InstallMethod::Dpkg(package) => format!("sudo apt-mark hold {package}"),
            InstallMethod::Rpm(package) => format!("sudo dnf versionlock add {package}"),
            InstallMethod::Nix => "pin the voxtype flake input".to_string(),
            InstallMethod::Other => format!(
                "hold voxtype at version {} in your package manager",
                env!("CARGO_PKG_VERSION")
            ),
        }
    }
}

fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

/// Ask each package manager which package owns the running executable,
/// then the conventional `/usr/bin/voxtype`.
pub fn detect_install_method(exe: &Path, runner: &dyn CommandRunner) -> InstallMethod {
    if exe.starts_with("/nix/store") {
        return InstallMethod::Nix;
    }
    let mut candidates = vec![exe.to_path_buf()];
    let usr_bin = PathBuf::from("/usr/bin/voxtype");
    if exe != usr_bin {
        candidates.push(usr_bin);
    }
    for path in &candidates {
        let Some(path) = path.to_str() else { continue };
        if let Some(package) = runner
            .output("pacman", &["-Qqo", path])
            .as_deref()
            .and_then(first_line)
        {
            return InstallMethod::Pacman(package);
        }
        if let Some(package) = runner
            .output("dpkg", &["-S", path])
            .as_deref()
            .and_then(first_line)
            .and_then(|line| line.split(": ").next().map(str::to_string))
            .map(|owner| owner.split(':').next().unwrap_or(&owner).to_string())
            .filter(|package| !package.is_empty() && !package.contains(' '))
        {
            return InstallMethod::Dpkg(package);
        }
        if let Some(package) = runner
            .output("rpm", &["-qf", "--queryformat", "%{NAME}", path])
            .as_deref()
            .and_then(first_line)
            .filter(|package| !package.contains(' '))
        {
            return InstallMethod::Rpm(package);
        }
    }
    InstallMethod::Other
}

/// The pin command for this machine, detected once per process.
pub fn system_pin_command() -> String {
    static PIN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PIN.get_or_init(|| {
        let exe = std::env::current_exe()
            .and_then(|exe| exe.canonicalize())
            .unwrap_or_else(|_| PathBuf::from("/usr/bin/voxtype"));
        detect_install_method(&exe, &SystemRunner).pin_command()
    })
    .clone()
}

// ------------------------------------------------- daemon success record

/// The accepted model still waiting for its first successful transcription,
/// if `current_model` is it. Read once at daemon startup.
pub fn pending_first_success(state_file: &Path, current_model: &str) -> bool {
    UpgradeState::load(state_file)
        .accepted
        .is_some_and(|accepted| accepted.model == current_model && !accepted.first_success)
}

/// Record that the accepted model transcribed successfully. Returns whether
/// anything changed.
pub fn record_first_success(state_file: &Path, current_model: &str) -> std::io::Result<bool> {
    let mut state = UpgradeState::load(state_file);
    match state.accepted.as_mut() {
        Some(accepted) if accepted.model == current_model && !accepted.first_success => {
            accepted.first_success = true;
            state.save(state_file)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

#[cfg(test)]
mod tests;
