//! Per-engine model catalogs and on-disk installation checks.
//!
//! Extracted from `src/tui/engine.rs` so `voxtype info models --json` and the
//! TUI's engine picker enumerate the same models. Whisper, Parakeet,
//! Moonshine and SenseVoice come from the central `setup::model` registry;
//! the remaining ONNX engines aren't registered there yet, so their
//! canonical names are listed here.

use std::path::Path;

use crate::config::Config;
use crate::setup::manifest::read_cached_manifest;
use crate::setup::model;

/// Every active 2.0 engine name that has a downloadable model catalog.
pub const CATALOG_ENGINES: &[&str] = &["whisper", "parakeet", "cohere", "gguf", "tinyasr"];

/// User-facing metadata for the unified 2.0 local speech backend.
pub const LOCAL_BACKEND_ID: &str = "voxasr";
pub const LOCAL_BACKEND_LABEL: &str = "VoxASR";
pub const LOCAL_BACKEND_DESCRIPTION: &str = "Native GGUF speech runtime";

/// Model family shown in Settings filters across all local VoxASR models.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ModelFamily {
    pub id: &'static str,
    pub label: &'static str,
}

/// Curated display order for local model families in Settings pickers.
pub const MODEL_FAMILIES: &[ModelFamily] = &[
    ModelFamily {
        id: "whisper",
        label: "Whisper",
    },
    ModelFamily {
        id: "parakeet",
        label: "Parakeet",
    },
    ModelFamily {
        id: "cohere",
        label: "Cohere",
    },
    ModelFamily {
        id: "nemotron",
        label: "Nemotron",
    },
    ModelFamily {
        id: "canary",
        label: "Canary",
    },
    ModelFamily {
        id: "moonshine",
        label: "Moonshine",
    },
    ModelFamily {
        id: "paraformer",
        label: "Paraformer",
    },
    ModelFamily {
        id: "sensevoice",
        label: "SenseVoice",
    },
    ModelFamily {
        id: "dolphin",
        label: "Dolphin",
    },
    ModelFamily {
        id: "omnilingual",
        label: "Omnilingual",
    },
    ModelFamily {
        id: "qwen3_asr",
        label: "Qwen3-ASR",
    },
    ModelFamily {
        id: "gigaam",
        label: "GigaAM",
    },
    ModelFamily {
        id: "kyutai",
        label: "Kyutai",
    },
    ModelFamily {
        id: "voxtral",
        label: "Voxtral",
    },
    ModelFamily {
        id: "tinyasr",
        label: "TinyASR",
    },
];

/// Classify any local model into its user-facing model family.
pub fn model_family(engine: &str, model: &str) -> ModelFamily {
    let lower = model.to_ascii_lowercase();
    let find = |id: &str| {
        MODEL_FAMILIES
            .iter()
            .copied()
            .find(|f| f.id == id)
            .expect("BUG: known family id must exist in MODEL_FAMILIES")
    };
    if lower.contains("nemotron") {
        return find("nemotron");
    }
    if lower.contains("canary") {
        return find("canary");
    }
    if lower.contains("moonshine") {
        return find("moonshine");
    }
    if lower.contains("paraformer") {
        return find("paraformer");
    }
    if lower.contains("sensevoice") {
        return find("sensevoice");
    }
    if lower.contains("dolphin") {
        return find("dolphin");
    }
    if lower.contains("omnilingual") {
        return find("omnilingual");
    }
    if lower.contains("qwen3") {
        return find("qwen3_asr");
    }
    if lower.contains("gigaam") {
        return find("gigaam");
    }
    if lower.contains("kyutai") {
        return find("kyutai");
    }
    if lower.contains("voxtral") {
        return find("voxtral");
    }
    if lower.contains("parakeet") {
        return find("parakeet");
    }
    if lower.contains("cohere") {
        return find("cohere");
    }
    if engine == "tinyasr" || lower.ends_with(".tzf") {
        return find("tinyasr");
    }
    match engine {
        "whisper" => find("whisper"),
        "parakeet" => find("parakeet"),
        "cohere" => find("cohere"),
        "moonshine" => find("moonshine"),
        "paraformer" => find("paraformer"),
        "sensevoice" => find("sensevoice"),
        "dolphin" => find("dolphin"),
        "omnilingual" => find("omnilingual"),
        _ if lower.contains("whisper") || lower.starts_with("ggml-") => find("whisper"),
        _ => ModelFamily {
            id: "gguf",
            label: "Other GGUF",
        },
    }
}

/// Whether `engine` is a retired 1.x ONNX-only engine kept solely so 1.x
/// configs deserialize cleanly and trigger migration.
pub const fn is_retired_onnx_engine(engine: &str) -> bool {
    matches!(
        engine.as_bytes(),
        b"moonshine" | b"sensevoice" | b"paraformer" | b"dolphin" | b"omnilingual"
    )
}

/// Whether a local model supports live streaming (`streaming = true`).
pub fn model_supports_streaming(engine: &str, model: &str) -> bool {
    match engine {
        "whisper" | "parakeet" | "cohere" | "tinyasr" => true,
        "gguf" => model::is_streaming_compatible_gguf(model),
        #[cfg(feature = "openvino-whisper")]
        "openvino" => true,
        _ => false,
    }
}

/// Honest streaming/offline capability label shared across `voxtype info models`,
/// setup, terminal settings (`voxtype configure`), and graphical settings.
pub fn model_streaming_capability_label(engine: &str, model: &str) -> &'static str {
    if model_supports_streaming(engine, model) {
        "streaming + offline"
    } else {
        "offline only"
    }
}

/// Models voxtype 2.0 knows how to download for `engine`.
pub fn model_catalog(engine: &str) -> Vec<&'static str> {
    match engine {
        "whisper" => model::valid_model_names(),
        "parakeet" => model::parakeet_gguf_models()
            .iter()
            .map(|entry| entry.name)
            .collect(),
        "cohere" => model::cohere_gguf_models()
            .iter()
            .map(|entry| entry.name)
            .collect(),
        "gguf" => model::handy_gguf_models()
            .iter()
            .chain(model::voxtype_gguf_models())
            .map(|entry| entry.name)
            .collect(),
        "tinyasr" => model::tinyasr_models()
            .iter()
            .map(|entry| entry.name)
            .collect(),
        #[cfg(feature = "openvino-whisper")]
        "openvino" => model::valid_openvino_model_names(),
        _ => Vec::new(),
    }
}

/// Choices runnable by this application's compiled backend, not the full registry.
pub fn supported_model_catalog(engine: &str) -> Vec<&'static str> {
    model_catalog(engine)
        .into_iter()
        .filter(|model| {
            crate::model_selection::BackendCapabilities::compiled().supports(engine, model)
        })
        .collect()
}

/// Default model name baked into voxtype for each engine. Used when a fresh
/// `[engine]` table has to be materialized — those structs require `model`
/// and the validator rejects a partial table.
pub const fn default_model(engine: &str) -> &'static str {
    match engine.as_bytes() {
        b"whisper" => "base.en",
        b"parakeet" => "parakeet-ultra-Q4_K_M.gguf",
        b"cohere" => "cohere-transcribe-03-2026-Q4_K_M.gguf",
        b"gguf" => "Qwen3-ASR-0.6B-Q8_0.gguf",
        b"tinyasr" => crate::config::DEFAULT_TINYASR_MODEL,
        #[cfg(feature = "openvino-whisper")]
        b"openvino" => "base.en-int8",
        _ => "",
    }
}

/// Directory a catalog entry occupies under the models dir.
///
/// Most engines name the directory exactly as the catalog (and the config
/// field) does. Moonshine and SenseVoice don't: their config values are short
/// (`base`, `small`) while the directory carries the engine prefix
/// (`moonshine-base`, `sensevoice-small`). Anything that looks for files on
/// disk has to go through here, or it reports installed models as missing.
pub fn model_dir_name(engine: &str, model: &str) -> String {
    match engine {
        "moonshine" => model::moonshine_dir_name(model)
            .unwrap_or(model)
            .to_string(),
        "sensevoice" => model::sensevoice_dir_name(model)
            .unwrap_or(model)
            .to_string(),
        "openvino" => model::openvino_dir_name(model).unwrap_or(model).to_string(),
        _ => model.to_string(),
    }
}

/// The `--model` value that downloads this catalog entry.
///
/// Every catalog engine resolves to one (#687); `None` only for engines that
/// have no catalog at all.
///
/// SenseVoice and Moonshine return their directory names rather than their
/// config values, because the short forms (`small`, `base`, `tiny`) are also
/// Whisper model names and Whisper wins those collisions in `setup --model`.
/// The remaining engines' catalog names are already directory names.
pub fn download_arg(engine: &str, model: &str) -> Option<String> {
    match engine {
        "whisper" | "parakeet" | "openvino" | "gguf" | "tinyasr" => Some(model.to_string()),
        "sensevoice" | "moonshine" => Some(model_dir_name(engine, model)),
        "paraformer" | "dolphin" | "omnilingual" | "cohere" => Some(model.to_string()),
        _ => None,
    }
}

/// The command that fetches `model` for `engine`, for missing-model errors.
/// ONNX and OpenVINO models are served from models.voxtype.io with
/// verified manifests, so errors point here rather than at an upstream
/// HuggingFace repo whose layout voxtype doesn't control.
pub fn download_command(engine: &str, model: &str) -> String {
    let arg = download_arg(engine, model).unwrap_or_else(|| model.to_string());
    format!("voxtype setup --download --model {arg}")
}

/// On-disk path for a TinyASR `.tzf` model under `models_dir`, accepting
/// catalog filenames (`en-ru-uk.tzf`), bare pack names (`en-ru-uk`), and
/// explicit filesystem paths.
pub(crate) fn tinyasr_model_path_in(models_dir: &Path, model: &str) -> std::path::PathBuf {
    let trimmed = model.trim();
    let trimmed = if trimmed.is_empty() {
        crate::config::DEFAULT_TINYASR_MODEL
    } else {
        trimmed
    };
    let expanded = crate::llm::expand_home(trimmed);
    if expanded.is_absolute() || trimmed.contains('/') || expanded.exists() {
        return expanded;
    }
    if let Some(pack) = model::find_tinyasr_model(trimmed) {
        return models_dir.join(pack.name);
    }
    if trimmed.to_ascii_lowercase().ends_with(".tzf") {
        models_dir.join(trimmed)
    } else {
        models_dir.join(format!("{trimmed}.tzf"))
    }
}

/// On-disk location of a model: a single file for Whisper, GGUF, and TinyASR
/// models, a directory for every ONNX engine.
fn model_path(models_dir: &Path, engine: &str, model: &str) -> std::path::PathBuf {
    if engine == "gguf" {
        return crate::model_selection::model_path_in(models_dir, model);
    }
    if engine == "tinyasr" {
        return tinyasr_model_path_in(models_dir, model);
    }
    if engine == "whisper" {
        models_dir.join(crate::transcribe::whisper::get_model_filename(model))
    } else {
        models_dir.join(model_dir_name(engine, model))
    }
}

/// What the cheap integrity check concluded about a model on disk.
///
/// "Cheap" is the whole point: this runs for every model on every listing, so
/// it may `stat` files and read a few bytes, but never hash them. See
/// [`verify_model`] for the thorough version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelHealth {
    /// Nothing on disk.
    Missing,
    /// On disk, and nothing checkable contradicts that.
    Present,
    /// On disk but demonstrably wrong. Each entry describes one problem in
    /// terms a user can act on.
    Corrupt(Vec<String>),
}

/// How much of a model's integrity could actually be established by hashing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelVerification {
    /// Every file matched the sha256 recorded when the model was downloaded.
    Ok,
    Corrupt(Vec<String>),
    /// There is nothing on record to compare against. The string says why, so
    /// a UI can distinguish "checked and fine" from "couldn't check".
    Unverifiable(&'static str),
}

/// Cheap integrity check for one model.
///
/// What can be checked depends on the engine, because the evidence available
/// differs (see the module docs on `crate::setup::manifest`):
///
/// - ONNX models downloaded since voxtype started caching manifests carry the
///   publisher's file list and sizes in their own directory, so a size
///   mismatch or a missing file is detectable by `stat` alone.
/// - Older ONNX installs have no cached manifest. Their expected file *names*
///   are still known, so a missing file is detectable; sizes are not, because
///   the compiled-in numbers have drifted from upstream.
/// - Whisper models are single flat files with no cached manifest beside them
///   (the download verifies them against the mirror's manifest, but nothing
///   is kept on disk to re-check later). The ggml file magic is the one exact
///   check available offline, and it catches the common failure of an error
///   page saved under a `.bin` name. A truncated whisper model with intact
///   magic reads as healthy here.
pub fn model_health(engine: &str, model: &str) -> ModelHealth {
    model_health_in(&Config::models_dir(), engine, model)
}

pub(crate) fn model_health_in(models_dir: &Path, engine: &str, model: &str) -> ModelHealth {
    let path = model_path(models_dir, engine, model);
    if !path.exists() {
        return ModelHealth::Missing;
    }

    if engine == "whisper" {
        if let Err(e) = model::validate_download(&path, None, model::ContentCheck::Ggml) {
            return ModelHealth::Corrupt(vec![format!("{}: {}", display_name(&path), e)]);
        }
        if let Some(ftype) = crate::transcribe::native::deprecated_whisper_quant_ftype(&path) {
            return ModelHealth::Corrupt(vec![format!(
                "{}: uses deprecated 1.x weight type {ftype} (only F32, F16, and Q8_0 are supported in voxtype 2.0)",
                display_name(&path)
            )]);
        }
        return ModelHealth::Present;
    }

    if let Some(gguf) = model::find_gguf_model(model).filter(|gguf| gguf.engine == engine) {
        return match model::validate_gguf_model(&path, gguf) {
            Ok(()) => ModelHealth::Present,
            Err(e) => ModelHealth::Corrupt(vec![format!("{}: {}", display_name(&path), e)]),
        };
    }

    if engine == "tinyasr" {
        let check = match model::find_tinyasr_model(model) {
            Some(pack) => model::validate_tinyasr_model(&path, pack),
            None => model::validate_download(&path, None, model::ContentCheck::Tzf),
        };
        return match check {
            Ok(()) => ModelHealth::Present,
            Err(e) => ModelHealth::Corrupt(vec![format!("{}: {}", display_name(&path), e)]),
        };
    }

    if engine == "openvino" {
        return match model::validate_openvino_model(&path) {
            Ok(()) => ModelHealth::Present,
            Err(e) => ModelHealth::Corrupt(vec![format!("{}: {}", display_name(&path), e)]),
        };
    }

    let mut problems = Vec::new();
    match read_cached_manifest(&path) {
        Some(manifest) => {
            for file in &manifest.files {
                let f = path.join(&file.path);
                match std::fs::metadata(&f) {
                    Ok(meta) if meta.len() == file.size => {}
                    Ok(meta) => problems.push(format!(
                        "{}: {} bytes on disk, manifest says {}",
                        file.path,
                        meta.len(),
                        file.size
                    )),
                    Err(_) => problems.push(format!("{}: missing", file.path)),
                }
            }
        }
        None => {
            // The registry keys ONNX models by directory name, which is not
            // the catalog name for moonshine and sensevoice.
            for name in model::expected_file_names(engine, &model_dir_name(engine, model)) {
                if !path.join(&name).exists() {
                    problems.push(format!("{}: missing", name));
                }
            }
        }
    }

    if problems.is_empty() {
        ModelHealth::Present
    } else {
        ModelHealth::Corrupt(problems)
    }
}

/// Hash every file of a model against the manifest recorded at download time.
///
/// Reads every byte, so this is only for `voxtype info models --verify`, never
/// the default listing.
pub fn verify_model(engine: &str, model: &str) -> ModelVerification {
    verify_model_in(&Config::models_dir(), engine, model)
}

pub(crate) fn verify_model_in(models_dir: &Path, engine: &str, model: &str) -> ModelVerification {
    let path = model_path(models_dir, engine, model);

    // Whatever the cheap check already found is still true, and costs nothing
    // to report here.
    if let ModelHealth::Corrupt(problems) = model_health_in(models_dir, engine, model) {
        return ModelVerification::Corrupt(problems);
    }

    if engine == "whisper" {
        return ModelVerification::Unverifiable(
            "whisper models are published without checksums, so only their \
             ggml header could be checked",
        );
    }

    if let Some(gguf) = model::find_gguf_model(model).filter(|gguf| gguf.engine == engine) {
        return match model::verify_gguf_model(&path, gguf) {
            Ok(()) => ModelVerification::Ok,
            Err(e) => ModelVerification::Corrupt(vec![format!("{}: {}", display_name(&path), e)]),
        };
    }

    if engine == "tinyasr" {
        let Some(pack) = model::find_tinyasr_model(model) else {
            return ModelVerification::Unverifiable(
                "custom TinyASR pack has no pinned checksum; only its .tzf header could be checked",
            );
        };
        return match model::verify_tinyasr_model(&path, pack) {
            Ok(()) => ModelVerification::Ok,
            Err(e) => ModelVerification::Corrupt(vec![format!("{}: {}", display_name(&path), e)]),
        };
    }

    let Some(manifest) = read_cached_manifest(&path) else {
        return ModelVerification::Unverifiable(
            "no manifest was recorded when this model was downloaded; \
             re-download it to enable verification",
        );
    };

    let mut problems = Vec::new();
    for file in &manifest.files {
        let f = path.join(&file.path);
        match model::sha256_file(&f) {
            Ok(hash) if hash == file.sha256.to_lowercase() => {}
            Ok(hash) => problems.push(format!(
                "{}: sha256 {} does not match the manifest's {}",
                file.path, hash, file.sha256
            )),
            Err(e) => problems.push(format!("{}: could not be read ({})", file.path, e)),
        }
    }

    if problems.is_empty() {
        ModelVerification::Ok
    } else {
        ModelVerification::Corrupt(problems)
    }
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

/// Is `model` usable from the models dir for `engine`?
///
/// False both for absent models and for present-but-damaged ones, so a caller
/// offering a picker never lists a model the daemon would fail to load.
pub fn model_installed(engine: &str, model: &str) -> bool {
    model_installed_in(&Config::models_dir(), engine, model)
}

pub(crate) fn model_installed_in(models_dir: &Path, engine: &str, model: &str) -> bool {
    model_health_in(models_dir, engine, model) == ModelHealth::Present
}

/// Catalog entries for `engine` that are actually on disk.
pub fn installed_models_for(engine: &str) -> Vec<String> {
    model_catalog(engine)
        .into_iter()
        .filter(|name| model_installed(engine, name))
        .map(|s| s.to_string())
        .collect()
}

/// The engine that owns a model name, and the value that engine's
/// `[section].model` expects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedModel {
    pub engine: &'static str,
    pub model: String,
}

/// Resolve a model name (as passed to `--model`) to the engine that owns it.
///
/// Whisper registry names win collisions, as they do for `setup --model`:
/// Moonshine's `base`/`tiny` and SenseVoice's `small` are also Whisper
/// names, so their prefixed directory forms (`moonshine-base`) are how the
/// other engines are reached. A path to a `.bin` file is a Whisper model.
/// Returns `None` for a name no catalog knows.
pub fn resolve_model(name: &str) -> Option<ResolvedModel> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    if model::is_valid_model(name) || name.ends_with(".bin") {
        return Some(ResolvedModel {
            engine: "whisper",
            model: name.to_string(),
        });
    }
    if name.to_ascii_lowercase().ends_with(".tzf") {
        return Some(ResolvedModel {
            engine: "tinyasr",
            model: name.to_string(),
        });
    }
    if name.contains('/') {
        return Some(ResolvedModel {
            engine: "whisper",
            model: name.to_string(),
        });
    }
    if let Some(resolved) = CATALOG_ENGINES
        .iter()
        .filter(|&&engine| engine != "whisper")
        .find_map(|&engine| {
            model_catalog(engine)
                .into_iter()
                .find(|entry| *entry == name || model_dir_name(engine, entry) == name)
                .map(|entry| ResolvedModel {
                    engine,
                    model: entry.to_string(),
                })
        })
    {
        return Some(resolved);
    }

    // Legacy 1.x model names are resolved after active 2.0 catalogs so 1.x
    // profiles or `--model` references can still infer their engine.
    for entry in model::valid_parakeet_model_names() {
        if entry == name {
            return Some(ResolvedModel {
                engine: "parakeet",
                model: entry.to_string(),
            });
        }
    }
    for entry in [
        "cohere-transcribe-q4f16",
        "cohere-transcribe-q4",
        "cohere-transcribe-int8",
        "cohere-transcribe-fp16",
    ] {
        if entry == name {
            return Some(ResolvedModel {
                engine: "cohere",
                model: entry.to_string(),
            });
        }
    }
    for entry in model::valid_moonshine_model_names() {
        if entry == name || model_dir_name("moonshine", entry) == name {
            return Some(ResolvedModel {
                engine: "moonshine",
                model: entry.to_string(),
            });
        }
    }
    for entry in model::valid_sensevoice_model_names() {
        if entry == name || model_dir_name("sensevoice", entry) == name {
            return Some(ResolvedModel {
                engine: "sensevoice",
                model: entry.to_string(),
            });
        }
    }
    for entry in ["paraformer-en", "paraformer-zh", "en", "zh"] {
        if entry == name {
            return Some(ResolvedModel {
                engine: "paraformer",
                model: entry.to_string(),
            });
        }
    }
    if name == "dolphin-base" {
        return Some(ResolvedModel {
            engine: "dolphin",
            model: "dolphin-base".to_string(),
        });
    }
    for entry in ["omnilingual-300m", "omnilingual-large", "300m"] {
        if entry == name {
            return Some(ResolvedModel {
                engine: "omnilingual",
                model: entry.to_string(),
            });
        }
    }
    for entry in model::valid_openvino_model_names() {
        if entry == name || model_dir_name("openvino", entry) == name {
            return Some(ResolvedModel {
                engine: "openvino",
                model: entry.to_string(),
            });
        }
    }
    if let Some(pack) = model::find_tinyasr_model(name) {
        return Some(ResolvedModel {
            engine: "tinyasr",
            model: pack.name.to_string(),
        });
    }

    None
}

/// How the daemon serves a per-recording `--model` override.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverrideRoute {
    /// Whisper is the active engine and the name isn't another engine's:
    /// Whisper's model manager serves it, as it always has. That includes
    /// names only a remote or CLI backend understands.
    WhisperManager,
    /// The override names the model the active engine already runs.
    Active,
    /// A model the active transcriber can't serve: another engine's, or a
    /// different model of the active non-Whisper engine.
    Separate {
        engine: crate::config::TranscriptionEngine,
        model: String,
    },
}

/// Decide how a `--model` override is served, or why it can't be.
pub fn override_route(config: &Config, name: &str) -> Result<OverrideRoute, String> {
    override_route_in(&Config::models_dir(), config, name)
}

pub(crate) fn override_route_in(
    models_dir: &Path,
    config: &Config,
    name: &str,
) -> Result<OverrideRoute, String> {
    use crate::config::TranscriptionEngine;

    let resolved = resolve_model(name);
    if config.engine == TranscriptionEngine::Whisper
        && resolved.as_ref().is_none_or(|r| r.engine == "whisper")
    {
        if config.whisper.effective_mode() == crate::config::WhisperMode::Local {
            if resolved.is_none() && crate::transcribe::whisper::model_filename(name).is_none() {
                return Err(format!(
                    "Unknown model '{name}'. Run `voxtype info models` to list available models."
                ));
            }
            crate::transcribe::whisper::resolve_model_path_in(models_dir, name).map_err(|e| {
                if model::is_valid_model(name) {
                    format!("{e}\nRun: voxtype setup --download --model {name}")
                } else {
                    format!("{e}\nCheck the model file path or run `voxtype info models` to list available models.")
                }
            })?;
        }
        if config.whisper.effective_mode() == crate::config::WhisperMode::Ctranslate2 {
            #[cfg(feature = "ctranslate2")]
            crate::model_selection::ctranslate2_model_path_for("model", name)?;
            #[cfg(not(feature = "ctranslate2"))]
            return Err("CTranslate2 requires a build with --features ctranslate2".into());
        }
        return Ok(OverrideRoute::WhisperManager);
    }
    if let Some(problem) = override_problem_in(models_dir, config, name) {
        return Err(problem);
    }
    let resolved = resolved.expect("override_problem rejects unresolvable names");
    let engine: TranscriptionEngine = resolved
        .engine
        .parse()
        .map_err(|_| format!("Model '{name}' belongs to an unknown engine"))?;
    if engine == config.engine && resolved.model == config.model_name() {
        return Ok(OverrideRoute::Active);
    }
    Ok(OverrideRoute::Separate {
        engine,
        model: resolved.model,
    })
}

/// Why a model override can't be used, phrased as a user-facing hint.
fn override_problem_in(models_dir: &Path, config: &Config, name: &str) -> Option<String> {
    let Some(resolved) = resolve_model(name) else {
        return Some(format!(
            "Unknown model '{name}'. Run `voxtype info models` to list available models."
        ));
    };
    // A Whisper path, or a name a remote/CLI backend resolves itself, can't
    // be checked against the local models directory.
    if resolved.engine == "whisper"
        && (!model::is_valid_model(&resolved.model)
            || config.whisper.effective_mode() != crate::config::WhisperMode::Local)
    {
        return None;
    }
    if model_installed_in(models_dir, resolved.engine, &resolved.model) {
        return None;
    }
    let download =
        download_arg(resolved.engine, &resolved.model).unwrap_or_else(|| resolved.model.clone());
    Some(format!(
        "Model '{name}' ({} engine) is not downloaded. Run: voxtype setup --download --model {download}",
        resolved.engine
    ))
}

/// Config for a transcriber serving a `--model` override: the user's
/// settings with `engine` and its model swapped in. Streaming is switched
/// off because override recordings take the batch path.
pub fn override_config(
    base: &Config,
    engine: crate::config::TranscriptionEngine,
    model: &str,
) -> Config {
    let mut config = base.clone();
    config.set_model_for(engine, model);
    config.whisper.streaming = false;
    if let Some(parakeet) = config.parakeet.as_mut() {
        parakeet.streaming = crate::config::ParakeetStreamingMode::Off;
    }
    if let Some(cohere) = config.cohere.as_mut() {
        cohere.streaming = false;
    }
    if let Some(gguf) = config.gguf.as_mut() {
        gguf.streaming = false;
    }
    if let Some(tinyasr) = config.tinyasr.as_mut() {
        tinyasr.streaming = false;
    }
    if let Some(openvino) = config.openvino.as_mut() {
        openvino.streaming = false;
    }
    if engine == crate::config::TranscriptionEngine::Whisper
        && config.whisper.effective_mode() == crate::config::WhisperMode::Remote
    {
        // The remote backend sends `remote_model`, not `model`, the same
        // substitution the Whisper model manager makes for its overrides.
        config.whisper.remote_model = Some(model.to_string());
    }
    config
}

/// The configuration a recording started with `record start --language`
/// runs with (#484): the recording's own configuration, after any `--model`
/// override, with `language` set on its engine the way `--language` sets it
/// (#860).
///
/// `Ok(None)` means the recording's engine already writes that language, so
/// the transcriber it would use anyway serves it. `Err` says why the
/// language cannot apply: an engine with no language setting, a value the
/// engine cannot take, or a model that writes only one other language.
pub fn language_override_config(
    base: &Config,
    model_override: Option<&str>,
    language: &str,
) -> Result<Option<Config>, String> {
    let recording = match model_override {
        None => base.clone(),
        Some(name) => match override_route(base, name)? {
            OverrideRoute::Active => base.clone(),
            OverrideRoute::WhisperManager => {
                override_config(base, crate::config::TranscriptionEngine::Whisper, name)
            }
            OverrideRoute::Separate { engine, model } => override_config(base, engine, &model),
        },
    };
    language_override_config_for(recording, language)
}

/// [`language_override_config`] once the recording's configuration is known.
fn language_override_config_for(
    recording: Config,
    language: &str,
) -> Result<Option<Config>, String> {
    if let Some(only) = recording.model_language() {
        let base = |code: &str| code.split(['-', '_']).next().map(str::to_ascii_lowercase);
        let other = language
            .split(',')
            .map(str::trim)
            .find(|code| *code != "auto" && base(code) != base(only));
        if let Some(code) = other {
            return Err(format!(
                "Language '{code}' is not available for {} / {}: the model writes only '{only}'",
                recording.engine.name(),
                recording.model_name()
            ));
        }
        // Its only language, or auto, is what the model writes anyway,
        // whether or not its engine has a setting to put it in.
        return Ok(None);
    }
    let mut with_language = recording.clone();
    with_language.set_engine_language(language)?;
    let unchanged = if recording.engine == crate::config::TranscriptionEngine::Whisper {
        let model = if recording.whisper.configured_mode() == crate::config::WhisperMode::Remote {
            recording
                .whisper
                .remote_model
                .as_deref()
                .filter(|m| !m.is_empty())
                .unwrap_or("whisper-1")
        } else {
            recording.whisper.model.as_str()
        };
        recording.whisper.effective_for_model(model).language == with_language.whisper.language
    } else {
        matches!(
            (serde_json::to_value(&recording), serde_json::to_value(&with_language)),
            (Ok(a), Ok(b)) if a == b
        )
    };
    Ok((!unchanged).then_some(with_language))
}

/// Whether the text of a recording served by `route` (the route of the
/// `--model` override `name`) counts as English for text cleanup.
///
/// The daemon builds one text processor, for the configured engine and
/// model. An override recording is transcribed by another model, possibly
/// another engine, so the language rule is asked again of the configuration
/// that recording runs with: an English-only configured model says nothing
/// about a multilingual override. `Active` is the configured model itself.
pub fn override_text_is_english(base: &Config, name: &str, route: &OverrideRoute) -> bool {
    let config = match route {
        OverrideRoute::Active => return true,
        OverrideRoute::WhisperManager => {
            let mut config = base.clone();
            config.whisper.model = name.to_string();
            config
        }
        OverrideRoute::Separate { engine, model } => override_config(base, *engine, model),
    };
    crate::setup::lard::is_english(config.text_language())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_set::ENGINE_NAMES;
    use crate::setup::manifest::{write_cached_manifest, Manifest, ManifestFile};

    /// Build a model directory and record a manifest describing exactly what
    /// was written, the way a real download leaves things.
    fn install_onnx_model(
        models_dir: &Path,
        engine: &str,
        model: &str,
        files: &[(&str, &[u8])],
    ) -> std::path::PathBuf {
        let dir = models_dir.join(model);
        std::fs::create_dir_all(&dir).unwrap();
        let mut entries = Vec::new();
        for (name, bytes) in files {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            entries.push(ManifestFile {
                path: (*name).to_string(),
                size: bytes.len() as u64,
                sha256: model::sha256_file(&path).unwrap(),
            });
        }
        write_cached_manifest(
            &dir,
            &Manifest {
                version: 1,
                model: model.to_string(),
                engine: engine.to_string(),
                files: entries,
            },
        );
        dir
    }

    /// The cheap tier: with a manifest on disk, a wrong size or a missing file
    /// is visible from `stat` alone.
    #[test]
    fn cached_manifest_sizes_catch_damage_without_hashing() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = install_onnx_model(
            tmp.path(),
            "parakeet",
            "parakeet-tdt-0.6b-v3-int8",
            &[
                ("encoder-model.int8.onnx", b"encoder bytes"),
                ("vocab.txt", b"vocab"),
            ],
        );
        assert_eq!(
            model_health_in(tmp.path(), "parakeet", "parakeet-tdt-0.6b-v3-int8"),
            ModelHealth::Present
        );

        // A truncated file: same name, fewer bytes.
        std::fs::write(dir.join("encoder-model.int8.onnx"), b"enc").unwrap();
        let problems = match model_health_in(tmp.path(), "parakeet", "parakeet-tdt-0.6b-v3-int8") {
            ModelHealth::Corrupt(p) => p,
            other => panic!("expected corrupt, got {:?}", other),
        };
        assert_eq!(problems.len(), 1, "{:?}", problems);
        assert!(
            problems[0].contains("3 bytes on disk") && problems[0].contains("says 13"),
            "{:?}",
            problems
        );

        // A file that went away entirely.
        std::fs::remove_file(dir.join("vocab.txt")).unwrap();
        match model_health_in(tmp.path(), "parakeet", "parakeet-tdt-0.6b-v3-int8") {
            ModelHealth::Corrupt(p) => {
                assert!(p.iter().any(|s| s == "vocab.txt: missing"), "{:?}", p)
            }
            other => panic!("expected corrupt, got {:?}", other),
        }
    }

    /// Models installed before voxtype cached manifests must not be called
    /// corrupt on the strength of the compiled-in sizes, which have drifted
    /// from upstream. Only a missing file is provable there.
    #[test]
    fn without_a_manifest_sizes_are_not_evidence_but_missing_files_are() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("parakeet-tdt-0.6b-v3-int8");
        std::fs::create_dir_all(&dir).unwrap();
        for name in [
            "encoder-model.int8.onnx",
            "decoder_joint-model.int8.onnx",
            "vocab.txt",
            "config.json",
        ] {
            // Sizes nowhere near the compiled-in expectations.
            std::fs::write(dir.join(name), b"stub").unwrap();
        }
        assert_eq!(
            model_health_in(tmp.path(), "parakeet", "parakeet-tdt-0.6b-v3-int8"),
            ModelHealth::Present,
            "compiled-in sizes must not be used as a corruption signal"
        );

        std::fs::remove_file(dir.join("vocab.txt")).unwrap();
        assert!(matches!(
            model_health_in(tmp.path(), "parakeet", "parakeet-tdt-0.6b-v3-int8"),
            ModelHealth::Corrupt(_)
        ));
    }

    /// Whisper has no manifest anywhere, so the ggml header is the only exact
    /// check. It catches an error page saved under a model name.
    #[test]
    fn whisper_health_rests_on_the_ggml_header() {
        let tmp = tempfile::tempdir().unwrap();
        let valid_ggml = [b"lmgg".as_slice(), &[0u8; 44]].concat();
        assert_eq!(
            model_health_in(tmp.path(), "whisper", "tiny"),
            ModelHealth::Missing
        );

        std::fs::write(tmp.path().join("ggml-tiny.bin"), b"lmgg\x00\x01").unwrap();
        assert!(matches!(
            model_health_in(tmp.path(), "whisper", "tiny"),
            ModelHealth::Corrupt(_)
        ));

        std::fs::write(tmp.path().join("ggml-tiny.bin"), &valid_ggml).unwrap();
        assert_eq!(
            model_health_in(tmp.path(), "whisper", "tiny"),
            ModelHealth::Present
        );

        std::fs::write(tmp.path().join("ggml-tiny.bin"), b"<!DOCTYPE html>").unwrap();
        match model_health_in(tmp.path(), "whisper", "tiny") {
            ModelHealth::Corrupt(p) => {
                assert!(p[0].contains("not a ggml model"), "{:?}", p)
            }
            other => panic!("expected corrupt, got {:?}", other),
        }
        assert!(!model_installed_in(tmp.path(), "whisper", "tiny"));
    }

    /// A Parakeet GGUF is one file, checked by its header and pinned size,
    /// and listed under the parakeet engine only. Without the GGUF branch the
    /// ONNX checks would look for encoder files inside it and call it corrupt.
    #[test]
    fn parakeet_gguf_health_rests_on_header_and_size() {
        let name = "parakeet-tdt-0.6b-v3-Q8_0.gguf";
        assert!(model_catalog("parakeet").contains(&name));
        assert!(!model_catalog("cohere").contains(&name));
        assert_eq!(
            resolve_model(name),
            Some(ResolvedModel {
                engine: "parakeet",
                model: name.to_string(),
            })
        );

        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(
            model_health_in(tmp.path(), "parakeet", name),
            ModelHealth::Missing
        );

        // Sparse, so the test does not write the real 740 MB.
        let size = model::find_gguf_model(name).unwrap().size;
        let file = std::fs::File::create(tmp.path().join(name)).unwrap();
        std::io::Write::write_all(&mut &file, b"GGUF").unwrap();
        file.set_len(size).unwrap();
        assert_eq!(
            model_health_in(tmp.path(), "parakeet", name),
            ModelHealth::Present
        );

        file.set_len(size - 1).unwrap();
        assert!(matches!(
            model_health_in(tmp.path(), "parakeet", name),
            ModelHealth::Corrupt(_)
        ));
    }

    /// Why the slow tier exists: content can rot without the size changing,
    /// and only hashing sees that.
    #[test]
    fn verify_catches_tampering_that_stat_cannot_see() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = install_onnx_model(
            tmp.path(),
            "dolphin",
            "dolphin-base",
            &[("model.onnx", b"original contents")],
        );
        assert_eq!(
            verify_model_in(tmp.path(), "dolphin", "dolphin-base"),
            ModelVerification::Ok
        );

        // Same length, different bytes.
        std::fs::write(dir.join("model.onnx"), b"tampered contents").unwrap();
        assert_eq!(
            model_health_in(tmp.path(), "dolphin", "dolphin-base"),
            ModelHealth::Present,
            "the cheap check cannot see a same-size change"
        );
        match verify_model_in(tmp.path(), "dolphin", "dolphin-base") {
            ModelVerification::Corrupt(p) => {
                assert!(p[0].contains("sha256"), "{:?}", p)
            }
            other => panic!("expected corrupt, got {:?}", other),
        }
    }

    /// Verification has to distinguish "checked and fine" from "nothing to
    /// check against", or a UI would show the second as the first.
    #[test]
    fn verification_is_explicit_about_what_it_could_not_check() {
        let tmp = tempfile::tempdir().unwrap();

        // Every expected file present, but no manifest: nothing to hash
        // against, which is where every install predating manifest caching
        // lands.
        let dir = tmp.path().join("dolphin-base");
        std::fs::create_dir_all(&dir).unwrap();
        for name in model::expected_file_names("dolphin", "dolphin-base") {
            std::fs::write(dir.join(name), b"whatever").unwrap();
        }
        match verify_model_in(tmp.path(), "dolphin", "dolphin-base") {
            ModelVerification::Unverifiable(why) => assert!(why.contains("re-download"), "{}", why),
            other => panic!("expected unverifiable, got {:?}", other),
        }

        std::fs::write(
            tmp.path().join("ggml-tiny.bin"),
            [b"lmgg".as_slice(), &[0u8; 44]].concat(),
        )
        .unwrap();
        match verify_model_in(tmp.path(), "whisper", "tiny") {
            ModelVerification::Unverifiable(why) => {
                assert!(why.contains("without checksums"), "{}", why)
            }
            other => panic!("expected unverifiable, got {:?}", other),
        }
    }

    #[test]
    fn resolve_model_keeps_legacy_1x_profile_names_resolvable() {
        assert_eq!(
            resolve_model("parakeet-tdt-0.6b-v3-int8"),
            Some(ResolvedModel {
                engine: "parakeet",
                model: "parakeet-tdt-0.6b-v3-int8".to_string(),
            })
        );
        assert_eq!(
            resolve_model("moonshine-base"),
            Some(ResolvedModel {
                engine: "moonshine",
                model: "base".to_string(),
            })
        );
        assert_eq!(
            resolve_model("parakeet-ultra-Q8_0.gguf"),
            Some(ResolvedModel {
                engine: "parakeet",
                model: "parakeet-ultra-Q8_0.gguf".to_string(),
            })
        );
    }

    #[test]
    fn fresh_engine_defaults_match_compiled_backends() {
        for (engine, expected) in [
            ("cohere", "cohere-transcribe-03-2026-Q4_K_M.gguf"),
            ("parakeet", "parakeet-ultra-Q4_K_M.gguf"),
        ] {
            assert_eq!(default_model(engine), expected, "{engine}");
        }
    }

    #[test]
    fn every_catalog_engine_has_models_and_a_default() {
        for engine in CATALOG_ENGINES {
            let catalog = model_catalog(engine);
            assert!(!catalog.is_empty(), "no catalog for '{}'", engine);
            let default = default_model(engine);
            assert!(!default.is_empty(), "no default model for '{}'", engine);
            assert!(
                catalog.contains(&default),
                "default model '{}' for '{}' is not in its own catalog",
                default,
                engine
            );
        }
    }

    #[test]
    fn retired_onnx_engines_have_empty_catalogs_and_defaults() {
        for engine in [
            "moonshine",
            "sensevoice",
            "paraformer",
            "dolphin",
            "omnilingual",
        ] {
            assert!(is_retired_onnx_engine(engine));
            assert!(model_catalog(engine).is_empty(), "{engine}");
            assert_eq!(default_model(engine), "", "{engine}");
        }
    }

    /// Regression (#662): sensevoice's config value is a short name and the
    /// downloader writes a differently-named directory. A caller asking "is
    /// the configured model installed?" passes the config value, so the
    /// lookup has to resolve it. The configure TUI probed the raw value and
    /// told users a working model was not downloaded.
    ///
    /// Pinned end to end rather than on the name mapping alone, because the
    /// mapping was always correct — it was the lookup that skipped it.
    #[test]
    fn an_installed_sensevoice_model_is_found_by_its_short_config_name() {
        let tmp = tempfile::tempdir().unwrap();
        install_onnx_model(
            tmp.path(),
            "sensevoice",
            "sensevoice-small",
            &[("model.onnx", b"weights"), ("tokens.txt", b"tokens")],
        );

        assert!(
            model_installed_in(tmp.path(), "sensevoice", "small"),
            "the short config value must resolve to the directory on disk"
        );
        assert!(
            model_installed_in(tmp.path(), "sensevoice", "sensevoice-small"),
            "the directory name itself must keep working"
        );
        assert!(!model_installed_in(tmp.path(), "sensevoice", "medium"));
    }

    /// The catalog covers every active local engine `config set engine` accepts.
    #[test]
    fn catalog_covers_the_settable_engines() {
        for name in ENGINE_NAMES {
            if *name == "elevenlabs" {
                // Cloud Scribe models are named in [elevenlabs], never downloaded.
                assert!(model_catalog(name).is_empty());
                assert_eq!(download_arg(name, "scribe_v3"), None);
                continue;
            }
            // Cloud engines: settable, with nothing to download.
            if matches!(*name, "deepgram" | "xai" | "assemblyai") {
                continue;
            }
            if is_retired_onnx_engine(name)
                || (*name == "openvino" && !cfg!(feature = "openvino-whisper"))
            {
                assert!(model_catalog(name).is_empty(), "{name}");
                continue;
            }
            assert!(
                CATALOG_ENGINES.contains(name),
                "engine '{}' is settable but has no model catalog",
                name
            );
        }
    }

    #[test]
    fn unknown_engine_has_an_empty_catalog() {
        assert!(model_catalog("nope").is_empty());
        assert_eq!(default_model("nope"), "");
    }

    fn install_whisper_model(models_dir: &Path, model: &str) {
        // A valid ggml header is at least 48 bytes.
        std::fs::write(
            models_dir.join(format!("ggml-{model}.bin")),
            [b"lmgg".as_slice(), &[0u8; 44]].concat(),
        )
        .unwrap();
    }

    fn parakeet_config(model: &str) -> Config {
        let mut config = Config::default();
        config.set_model_for(crate::config::TranscriptionEngine::Parakeet, model);
        config
    }

    #[test]
    fn resolve_model_finds_the_owning_engine() {
        let whisper = resolve_model("large-v3-turbo").unwrap();
        assert_eq!(
            (whisper.engine, whisper.model.as_str()),
            ("whisper", "large-v3-turbo")
        );

        let parakeet = resolve_model("parakeet-ultra-Q8_0.gguf").unwrap();
        assert_eq!(parakeet.engine, "parakeet");

        let cohere = resolve_model("cohere-transcribe-03-2026-Q4_K_M.gguf").unwrap();
        assert_eq!(cohere.engine, "cohere");

        let gguf = resolve_model("moonshine-base-Q8_0.gguf").unwrap();
        assert_eq!(gguf.engine, "gguf");

        // A Whisper model file given by path.
        assert_eq!(
            resolve_model("/models/custom.bin").unwrap().engine,
            "whisper"
        );

        assert_eq!(resolve_model("no-such-model"), None);
        assert_eq!(resolve_model("  "), None);
    }

    #[test]
    fn whisper_wins_short_name_collisions() {
        assert_eq!(resolve_model("base").unwrap().engine, "whisper");
        let moonshine = resolve_model("moonshine-base-Q8_0.gguf").unwrap();
        assert_eq!(
            (moonshine.engine, moonshine.model.as_str()),
            ("gguf", "moonshine-base-Q8_0.gguf")
        );
    }

    #[test]
    fn local_whisper_rejects_unknown_override_before_recording() {
        let tmp = tempfile::tempdir().unwrap();
        let problem = override_route_in(tmp.path(), &Config::default(), "nonexistent")
            .expect_err("unknown local models must not reach recording");
        assert!(problem.contains("nonexistent"), "{problem}");
        assert!(problem.contains("voxtype info models"), "{problem}");
    }

    #[test]
    fn remote_whisper_engine_keeps_its_model_manager_route() {
        let tmp = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.whisper.mode = Some(crate::config::WhisperMode::Remote);
        assert_eq!(config.engine, crate::config::TranscriptionEngine::Whisper);
        // Remote model names do not require local files.
        for name in ["large-v3", "gpt-4o-transcribe"] {
            assert_eq!(
                override_route_in(tmp.path(), &config, name),
                Ok(OverrideRoute::WhisperManager),
                "{name}"
            );
        }
    }

    #[test]
    fn cross_engine_override_gets_its_own_transcriber() {
        let tmp = tempfile::tempdir().unwrap();
        install_whisper_model(tmp.path(), "base.en");
        let config = parakeet_config("parakeet-tdt-0.6b-v2");
        assert_eq!(
            override_route_in(tmp.path(), &config, "base.en"),
            Ok(OverrideRoute::Separate {
                engine: crate::config::TranscriptionEngine::Whisper,
                model: "base.en".to_string(),
            })
        );
    }

    #[test]
    fn overriding_with_the_active_model_needs_nothing_new() {
        let tmp = tempfile::tempdir().unwrap();
        let gguf = "parakeet-tdt-0.6b-v3-Q8_0.gguf";
        let size = crate::setup::model::find_gguf_model(gguf).unwrap().size;
        let file = std::fs::File::create(tmp.path().join(gguf)).unwrap();
        file.set_len(size).unwrap();
        use std::io::Write;
        (&file).write_all(b"GGUF").unwrap();
        let config = parakeet_config(gguf);
        assert_eq!(
            override_route_in(tmp.path(), &config, gguf),
            Ok(OverrideRoute::Active)
        );
    }

    #[test]
    fn unusable_overrides_fail_with_a_remedy() {
        let tmp = tempfile::tempdir().unwrap();
        let config = parakeet_config("parakeet-ultra-Q8_0.gguf");

        let unknown = override_route_in(tmp.path(), &config, "no-such-model").unwrap_err();
        assert!(
            unknown.contains("Unknown model 'no-such-model'"),
            "{unknown}"
        );
        assert!(unknown.contains("voxtype info models"), "{unknown}");

        let missing =
            override_route_in(tmp.path(), &config, "moonshine-base-Q8_0.gguf").unwrap_err();
        assert!(missing.contains("not downloaded"), "{missing}");
        assert!(
            missing.contains("voxtype setup --download --model moonshine-base-Q8_0.gguf"),
            "{missing}"
        );
    }
    /// English-only cleanup follows the model that made the recording, not
    /// the configured one (#696).
    #[test]
    fn an_override_recording_is_english_only_if_its_own_model_says_so() {
        use crate::config::TranscriptionEngine::{Cohere, Moonshine, Parakeet};
        let separate = |engine, model: &str| OverrideRoute::Separate {
            engine,
            model: model.to_string(),
        };
        let english = |base: &Config, name: &str, route: OverrideRoute| {
            override_text_is_english(base, name, &route)
        };

        // English because of the configured model: `base.en` on automatic.
        let mut by_model = Config::default();
        by_model.whisper.model = "base.en".into();
        by_model.whisper.language = crate::config::LanguageConfig::Single("auto".into());
        assert_eq!(by_model.text_language(), Some("en"));
        assert!(english(&by_model, "base.en", OverrideRoute::Active));
        assert!(english(
            &by_model,
            "small.en",
            OverrideRoute::WhisperManager
        ));
        assert!(!english(
            &by_model,
            "large-v3-turbo",
            OverrideRoute::WhisperManager
        ));
        assert!(!english(
            &by_model,
            "/models/ggml-custom.bin",
            OverrideRoute::WhisperManager
        ));
        assert!(english(
            &by_model,
            "parakeet-tdt-0.6b-v2",
            separate(Parakeet, "parakeet-tdt-0.6b-v2")
        ));
        assert!(!english(
            &by_model,
            "parakeet-tdt-0.6b-v3",
            separate(Parakeet, "parakeet-tdt-0.6b-v3")
        ));
        assert!(!english(
            &by_model,
            "moonshine-base-ja",
            separate(Moonshine, "base-ja")
        ));

        // English because the engine was told so: another Whisper model
        // gets the same language, another engine is asked for its own.
        let mut by_engine = Config::default();
        by_engine.whisper.model = "large-v3-turbo".into();
        assert_eq!(by_engine.text_language(), Some("en"));
        assert!(english(
            &by_engine,
            "large-v3",
            OverrideRoute::WhisperManager
        ));
        assert!(!english(
            &by_engine,
            "parakeet-tdt-0.6b-v3",
            separate(Parakeet, "parakeet-tdt-0.6b-v3")
        ));
        let mut french_cohere = by_engine.clone();
        french_cohere.cohere = Some(crate::config::CohereConfig {
            language: "fr".into(),
            ..Default::default()
        });
        assert!(!english(
            &french_cohere,
            "cohere-transcribe-03-2026-Q4_K_M.gguf",
            separate(Cohere, "cohere-transcribe-03-2026-Q4_K_M.gguf")
        ));

        // English because the user declared it: that covers a multilingual
        // override, and still yields to a model that only writes Japanese.
        let mut declared = parakeet_config("parakeet-tdt-0.6b-v3");
        declared.text.language = "en".into();
        assert!(english(
            &declared,
            "parakeet-ultra-Q8_0.gguf",
            separate(Parakeet, "parakeet-ultra-Q8_0.gguf")
        ));
        assert!(!english(
            &declared,
            "moonshine-base-ja",
            separate(Moonshine, "base-ja")
        ));
    }

    #[test]
    fn whisper_model_path_does_not_double_wrap_raw_filenames() {
        let dir = Path::new("/models");
        assert_eq!(
            model_path(dir, "whisper", "base.en"),
            dir.join("ggml-base.en.bin")
        );
        assert_eq!(
            model_path(dir, "whisper", "ggml-medium.en-q8_0.bin"),
            dir.join("ggml-medium.en-q8_0.bin")
        );
        assert_eq!(
            model_path(dir, "whisper", "custom-quant.gguf"),
            dir.join("custom-quant.gguf")
        );
    }

    #[test]
    fn a_recording_language_sets_the_recordings_engine_or_says_why_not() {
        let mut whisper = Config::default();
        whisper.whisper.model = "large-v3-turbo".into();
        whisper.whisper.language = crate::config::LanguageConfig::Single("es".into());
        let english = language_override_config(&whisper, None, "en")
            .unwrap()
            .unwrap();
        assert_eq!(english.active_language(), Some("en"));
        assert_eq!(whisper.active_language(), Some("es"));
        // Already the engine's language: the usual transcriber serves it.
        assert!(language_override_config(&whisper, None, "es")
            .unwrap()
            .is_none());

        let mut cohere = Config::default();
        cohere.set_model_for(
            crate::config::TranscriptionEngine::Cohere,
            "cohere-transcribe-q4f16",
        );
        let german = language_override_config(&cohere, None, "de")
            .unwrap()
            .unwrap();
        assert_eq!(german.cohere.unwrap().language, "de");
        assert!(language_override_config(&cohere, None, "auto").is_err());

        let mut english_only = Config::default();
        english_only.whisper.model = "base.en".into();
        let err = language_override_config(&english_only, None, "de").unwrap_err();
        assert!(err.contains("writes only 'en'"), "{err}");
        assert!(language_override_config(&english_only, None, "en")
            .unwrap()
            .is_none());

        let mut parakeet = Config::default();
        parakeet.set_model_for(
            crate::config::TranscriptionEngine::Parakeet,
            "parakeet-tdt-0.6b-v3",
        );
        let err = language_override_config(&parakeet, None, "de").unwrap_err();
        assert!(err.contains("has no language setting"), "{err}");
        // An English-only Parakeet writes English whatever it is told.
        parakeet.set_model_for(
            crate::config::TranscriptionEngine::Parakeet,
            "parakeet-tdt-0.6b-v2",
        );
        assert!(language_override_config(&parakeet, None, "en")
            .unwrap()
            .is_none());
    }

    #[test]
    fn every_catalog_model_maps_to_a_curated_family() {
        for engine in CATALOG_ENGINES {
            for name in model_catalog(engine) {
                let family = model_family(engine, name);
                assert!(
                    MODEL_FAMILIES.contains(&family),
                    "{engine}/{name} fell back to {family:?}"
                );
            }
        }
    }

    #[test]
    fn recording_language_override_wins_over_whisper_model_overrides() {
        let dir = tempfile::TempDir::new().unwrap();
        let breeze_path = dir.path().join("ggml-breeze-asr-25-q8_0.bin");
        std::fs::write(&breeze_path, b"stub").unwrap();
        let breeze_str = breeze_path.to_string_lossy().into_owned();

        let mut cfg = Config::default();
        cfg.whisper.model = "large-v3-turbo".into();
        cfg.whisper.language = crate::config::LanguageConfig::Single("en".into());
        cfg.whisper.secondary_model = Some(breeze_str.clone());
        cfg.whisper.overrides.insert(
            "ggml-breeze-asr-25-q8_0.bin".into(),
            crate::config::WhisperModelOverride {
                language: Some(crate::config::LanguageConfig::Single("zh".into())),
                initial_prompt: Some("以下是繁體中文的句子。".into()),
                translate: Some(false),
            },
        );

        // Requesting "zh" matches the model's override -> Ok(None) (reuses cached model).
        assert!(language_override_config(&cfg, Some(&breeze_str), "zh")
            .unwrap()
            .is_none());

        // Requesting "en" differs from override "zh" -> returns an explicit override
        // config with language = "en" while keeping initial_prompt and translate.
        let forced_en = language_override_config(&cfg, Some(&breeze_str), "en")
            .unwrap()
            .expect("explicit --language en must override per-model language zh");
        let eff = forced_en.whisper.effective_for_model(&breeze_str);
        assert_eq!(
            eff.language,
            crate::config::LanguageConfig::Single("en".into())
        );
        assert_eq!(
            eff.initial_prompt.as_deref(),
            Some("以下是繁體中文的句子。")
        );
        assert!(!eff.translate);

        // override_text_is_english recognizes the secondary model's overridden "zh" language.
        assert!(!override_text_is_english(
            &cfg,
            &breeze_str,
            &OverrideRoute::WhisperManager
        ));
    }

    #[test]
    fn gguf_streaming_capabilities_distinguish_moonshine_streaming_from_offline_models() {
        assert!(model_supports_streaming(
            "gguf",
            "moonshine-streaming-small-Q8_0.gguf"
        ));
        assert_eq!(
            model_streaming_capability_label("gguf", "moonshine-streaming-small-Q8_0.gguf"),
            "streaming + offline"
        );
        for offline in [
            "moonshine-base-Q8_0.gguf",
            "moonshine-tiny-Q8_0.gguf",
            "SenseVoiceSmall-Q8_0.gguf",
            "Qwen3-ASR-0.6B-Q8_0.gguf",
            "paraformer-en-Q8_0.gguf",
            "voxtral-mini-3b-Q4_K_M.gguf",
        ] {
            assert!(!model_supports_streaming("gguf", offline), "{offline}");
            assert_eq!(
                model_streaming_capability_label("gguf", offline),
                "offline only",
                "{offline}"
            );
        }

        // Batch model overrides turn off gguf.streaming cleanly.
        let streaming_gguf = Config {
            engine: crate::config::TranscriptionEngine::Gguf,
            gguf: Some(crate::config::GgufConfig {
                model: "moonshine-streaming-small-Q8_0.gguf".into(),
                architecture: "moonshine_streaming".into(),
                language: "en".into(),
                streaming: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let overridden = override_config(
            &streaming_gguf,
            crate::config::TranscriptionEngine::Gguf,
            "moonshine-base-Q8_0.gguf",
        );
        assert!(!overridden.gguf.as_ref().unwrap().streaming);
    }

    #[test]
    fn tinyasr_catalog_family_health_and_resolution() {
        assert!(CATALOG_ENGINES.contains(&"tinyasr"));
        assert_eq!(default_model("tinyasr"), "en-ru-uk.tzf");
        assert_eq!(model_catalog("tinyasr").len(), 37);
        assert!(model_supports_streaming("tinyasr", "en-ru-uk.tzf"));
        assert_eq!(
            model_streaming_capability_label("tinyasr", "en-ru-uk.tzf"),
            "streaming + offline"
        );

        let family = model_family("tinyasr", "en-ru-uk.tzf");
        assert_eq!(family.id, "tinyasr");
        assert_eq!(family.label, "TinyASR");
        assert_eq!(model_family("other", "custom.tzf").id, "tinyasr");

        assert_eq!(
            resolve_model("en-ru-uk.tzf"),
            Some(ResolvedModel {
                engine: "tinyasr",
                model: "en-ru-uk.tzf".to_string(),
            })
        );
        assert_eq!(
            resolve_model("en-ru-uk"),
            Some(ResolvedModel {
                engine: "tinyasr",
                model: "en-ru-uk.tzf".to_string(),
            })
        );
        assert_eq!(
            resolve_model("/models/custom.tzf"),
            Some(ResolvedModel {
                engine: "tinyasr",
                model: "/models/custom.tzf".to_string(),
            })
        );

        let tmp = tempfile::tempdir().unwrap();
        let pack = model::find_tinyasr_model("en-ru-uk.tzf").unwrap();
        assert_eq!(
            model_health_in(tmp.path(), "tinyasr", "en-ru-uk.tzf"),
            ModelHealth::Missing
        );

        let file = std::fs::File::create(tmp.path().join(pack.name)).unwrap();
        std::io::Write::write_all(&mut &file, b"TZF7").unwrap();
        file.set_len(pack.size).unwrap();
        assert_eq!(
            model_health_in(tmp.path(), "tinyasr", "en-ru-uk.tzf"),
            ModelHealth::Present
        );
        assert_eq!(
            model_health_in(tmp.path(), "tinyasr", "en-ru-uk"),
            ModelHealth::Present
        );
        assert!(matches!(
            verify_model_in(tmp.path(), "tinyasr", "en-ru-uk.tzf"),
            ModelVerification::Corrupt(_)
        ));

    }

    #[test]
    fn ctranslate2_override_route_validates_directory_or_compiled_feature() {
        let dir = tempfile::tempdir().unwrap();
        let model_dir = dir.path().join("ct2");
        std::fs::create_dir(&model_dir).unwrap();
        for name in [
            "model.bin",
            "config.json",
            "tokenizer.json",
            "vocabulary.txt",
        ] {
            std::fs::write(model_dir.join(name), b"fixture").unwrap();
        }
        let mut config = Config::default();
        config.whisper.mode = Some(crate::config::WhisperMode::Ctranslate2);

        let valid = override_route_in(dir.path(), &config, model_dir.to_str().unwrap());
        let bad_name = override_route_in(dir.path(), &config, "base.en");
        if cfg!(feature = "ctranslate2") {
            assert_eq!(valid, Ok(OverrideRoute::WhisperManager));
            let err = bad_name.unwrap_err();
            assert!(err.contains("model must be an absolute path"), "{err}");
        } else {
            assert!(valid.unwrap_err().contains("--features ctranslate2"));
            assert!(bad_name.unwrap_err().contains("--features ctranslate2"));
        }
    }
}
