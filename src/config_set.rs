//! Programmatic mutation of the on-disk config file from the CLI.
//!
//! Backs `voxtype config set <KEY> <VALUE>` and `voxtype config unset <KEY>`.
//! These are the same operations the TUI sections perform (see `src/tui/`),
//! exposed non-interactively so external tools (the Quickshell engine picker,
//! an Omarchy settings panel, shell scripts) can change settings without
//! rendering a TUI.
//!
//! `engine` keeps its own entry point, [`set_engine`], because it predates
//! the generic path and its error messages and exit codes are part of the
//! published CLI contract.
//!
//! Validation rules mirror the TUI:
//!   1. The key must be in the [`crate::config::schema`] allowlist.
//!   2. The value must type-check and be in range for that key.
//!   3. For keys belonging to an optionally-compiled engine, the binary must
//!      have been built with the matching Cargo feature. The TUI surfaces
//!      this as a warning; the CLI treats it as a hard error since there's
//!      no interactive escape hatch.
//!
//! Comments and unrelated fields are preserved via `toml_edit` (through
//! `ConfigEditor`). Saves go through the same atomic write + validation
//! pipeline as the TUI, so a change that would stop the daemon loading is
//! rolled back instead of written.

use std::path::PathBuf;

use crate::config::schema::{self, Found, TypedValue, ValueError};
use crate::config::TranscriptionEngine;
use crate::tui::{ConfigEditor, EditorError};

#[derive(Debug, thiserror::Error)]
pub enum ConfigSetError {
    #[error(
        "unknown engine '{0}'. Valid engines: {}",
        TranscriptionEngine::names_csv()
    )]
    UnknownEngine(String),

    #[error(
        "engine '{0}' is not available in this voxtype 2.0 binary.\n  \
         Use an active engine (`voxtype info engines`) or run `voxtype setup migrate` if migrating from 1.x."
    )]
    FeatureNotCompiled(String),

    #[error(
        "unknown config key '{0}'.\n  \
         Run `voxtype config schema` to list every settable key."
    )]
    UnknownKey(String),

    #[error("{0}")]
    BadValue(#[from] ValueError),

    #[error("{0}")]
    IncompatibleModel(String),

    /// An engine this binary was built without, with the fix for how this
    /// copy of voxtype was installed (see `crate::setup::install_hint`).
    #[error(
        "engine '{engine}' is not compiled into this binary. To use it, {hint}. Config unchanged."
    )]
    EngineNotCompiled { engine: String, hint: String },

    #[error(
        "'{key}' belongs to '{feature}', which is not enabled in this voxtype 2.0 binary.\n  \
         Run `voxtype info engines` for active backends, or `voxtype setup migrate` if migrating from 1.x."
    )]
    KeyFeatureNotCompiled {
        key: &'static str,
        feature: &'static str,
    },

    /// A profile key or name the CLI refuses, with why.
    #[error("{0}")]
    Profile(String),

    #[error("config editor: {0}")]
    Editor(#[from] EditorError),
}

impl ConfigSetError {
    /// Process exit code for this failure, matching the contract in
    /// `voxtype config set --help`: 2 for anything the user can fix by
    /// changing the command, 1 for filesystem and validation failures.
    pub fn exit_code(&self) -> i32 {
        match self {
            ConfigSetError::UnknownEngine(_)
            | ConfigSetError::FeatureNotCompiled(_)
            | ConfigSetError::UnknownKey(_)
            | ConfigSetError::BadValue(_)
            | ConfigSetError::IncompatibleModel(_)
            | ConfigSetError::EngineNotCompiled { .. }
            | ConfigSetError::KeyFeatureNotCompiled { .. }
            | ConfigSetError::Profile(_) => 2,
            ConfigSetError::Editor(_) => 1,
        }
    }
}

/// Engines the settings UIs offer, in [`TranscriptionEngine`] declaration
/// order: the TUI picker, the schema's `engine` choices (which the Omarchy
/// panel lists) and `info engines`. `config set engine` accepts any compiled
/// engine, `soniox` included. Being listed does not mean an engine has models
/// to download; [`crate::model_catalog::CATALOG_ENGINES`] lists those, and
/// the cloud engine `deepgram` is here without being there. `soniox` is not
/// listed: it is configured through its own `[soniox]` table, nor is
/// `voxtype-cloud`, which `voxtype cloud trial` sets up. The
/// `engine_names_track_the_enum` test pins this list against the enum so a
/// new variant can't be silently forgotten.
pub const ENGINE_NAMES: &[&str] = &[
    "whisper",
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
    "deepgram",
    "xai",
    "assemblyai",
    "elevenlabs",
];

/// Is the engine name one we recognize at all?
///
/// Iterates the [`TranscriptionEngine`] variants and matches the exact
/// canonical lowercase name. Case-sensitive (so callers can detect typos
/// like `"Whisper"` before applying them to config). New engine variants
/// are picked up automatically via `strum::EnumIter`.
pub fn parse_engine(name: &str) -> Option<TranscriptionEngine> {
    use strum::IntoEnumIterator;
    TranscriptionEngine::iter().find(|e| e.name() == name)
}

/// Was this binary compiled with the feature needed to run the given engine?
///
/// Whisper, Soniox, and Deepgram are unconditional (Soniox was
/// un-feature-gated in #441); every other engine is gated on the
/// corresponding Cargo feature.
/// This is the source-of-truth check that matches what the TUI shows on
/// source builds (see `EngineState::refresh_binary_match` in
/// `src/tui/engine.rs`). The TUI's `compiled_features()` list in
/// `src/setup/binary.rs`, so we evaluate `cfg!` directly here rather than
/// coupling validation to its user-facing labels.
///
/// The answer comes from [`TranscriptionEngine::info`], an exhaustive match,
/// so adding a new variant produces a compile error there, not a silent
/// `false` at runtime. A wildcard arm once hid `soniox` from this check for
/// several months.
pub fn engine_feature_compiled(name: &str) -> bool {
    let Some(engine) = parse_engine(name) else {
        return false;
    };
    engine.info().compiled
}

/// Engines compiled into this binary, in canonical display order.
pub fn compiled_engines() -> Vec<TranscriptionEngine> {
    ENGINE_NAMES
        .iter()
        .filter_map(|name| parse_engine(name))
        .filter(|engine| engine.info().compiled)
        .collect()
}

/// Model configured for `config.engine`, falling back to that engine's default
/// when its table is omitted from `config.toml`.
pub fn active_engine_model(config: &crate::config::Config) -> String {
    let mut probe = config.clone();
    let Ok(model) = probe.update_section(config.engine, |section| {
        Ok::<_, std::convert::Infallible>(section.model().to_string())
    });
    model
}

fn engine_not_compiled_hint(engine: TranscriptionEngine) -> String {
    if matches!(
        engine,
        TranscriptionEngine::Moonshine
            | TranscriptionEngine::SenseVoice
            | TranscriptionEngine::Paraformer
            | TranscriptionEngine::Dolphin
            | TranscriptionEngine::Omnilingual
    ) {
        "switch to a 2.0 GGUF or Whisper backend (`voxtype setup migrate`); ONNX engines were removed in voxtype 2.0".to_string()
    } else {
        crate::setup::install_hint::hint(crate::setup::install_hint::Need::Feature(engine.name()))
            .to_string()
    }
}

/// Set the active engine in the config file at `path`.
///
/// Validates the name and the compiled-feature gate before touching disk.
/// If the file doesn't exist, an empty document is created and `engine = ".."`
/// is written at the root. If it exists, `toml_edit` updates only the
/// `engine` key and seeds the model only when absent, preserving explicit
/// models, comments and other fields.
pub fn set_engine(path: PathBuf, name: &str) -> Result<PathBuf, ConfigSetError> {
    set_engine_with_models(path, name, &crate::config::Config::models_dir())
}

/// `set_engine` with the directory an engine switch searches for an installed
/// model to adopt. Tests pass a tempdir so the outcome does not depend on
/// which models the machine running them happens to have.
fn set_engine_with_models(
    path: PathBuf,
    name: &str,
    models_dir: &std::path::Path,
) -> Result<PathBuf, ConfigSetError> {
    if parse_engine(name).is_none() {
        return Err(ConfigSetError::UnknownEngine(name.to_string()));
    }
    if !engine_feature_compiled(name) {
        return Err(ConfigSetError::FeatureNotCompiled(name.to_string()));
    }

    let mut editor = ConfigEditor::load_from_path(path)?;
    if matches!(name, "parakeet" | "cohere") {
        let retained = editor.get_string(name, "model");
        let model =
            crate::model_selection::select_engine_model_in(name, retained.as_deref(), models_dir)
                .map_err(ConfigSetError::IncompatibleModel)?;
        let streaming = editor.get_bool(name, "streaming").unwrap_or_else(|| {
            editor
                .get_string(name, "streaming")
                .and_then(|s| crate::config::ParakeetStreamingMode::parse(&s))
                .is_some_and(|m| m.is_enabled())
        });
        crate::model_selection::validate_mode(name, &model, streaming)
            .map_err(ConfigSetError::IncompatibleModel)?;
        crate::model_selection::validate_ready(name, &model)
            .map_err(ConfigSetError::IncompatibleModel)?;
        editor.set_string(name, "model", &model);
    }
    if name == "gguf" {
        let retained = editor.get_string("gguf", "model");
        let model =
            crate::model_selection::select_engine_model_in("gguf", retained.as_deref(), models_dir)
                .map_err(ConfigSetError::IncompatibleModel)?;
        let metadata =
            crate::setup::model::find_pending_gguf_model(&model).filter(|entry| entry.runnable);
        let architecture = metadata
            .map(|entry| entry.arch.to_string())
            .or_else(|| editor.get_string("gguf", "architecture"))
            .ok_or_else(|| ConfigSetError::IncompatibleModel("A custom GGUF model requires gguf.architecture before switching engines. Config unchanged.".into()))?;
        let language = retained
            .as_deref()
            .filter(|retained| *retained == model)
            .and_then(|_| editor.get_string("gguf", "language"))
            .or_else(|| {
                metadata
                    .and_then(|entry| entry.languages.first().copied())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "auto".into());
        editor.set_string("gguf", "model", &model);
        editor.set_string("gguf", "architecture", &architecture);
        editor.set_string("gguf", "language", &language);
        crate::model_selection::validate_gguf_choice(
            &model,
            &architecture,
            &language,
            editor.get_bool("gguf", "streaming").unwrap_or(false),
        )
        .and_then(|()| crate::model_selection::validate_ready("gguf", &model))
        .map_err(ConfigSetError::IncompatibleModel)?;
    }
    editor.set_string("", "engine", name);
    sync_dictation_to_engine(&mut editor, name);
    let default = crate::model_catalog::default_model(name);
    if !default.is_empty() && editor.get_string(name, "model").is_none() {
        editor.set_string(name, "model", default);
    }
    editor.save()?;
    Ok(editor.path().to_path_buf())
}

/// Commit an explicit installed model and engine in one validated save.
/// Browsing and download-only operations must never call this entry point.
pub fn select_model(
    path: PathBuf,
    engine: &str,
    model: &str,
    language: Option<&str>,
    keep_source: bool,
) -> Result<PathBuf, ConfigSetError> {
    select_model_in(
        path,
        engine,
        model,
        language,
        &crate::config::Config::models_dir(),
        keep_source,
    )
}

/// `select_model` against an explicit models directory, so tests and
/// calibration do not depend on which models the machine running them has
/// installed.
pub(crate) fn select_model_in(
    path: PathBuf,
    engine: &str,
    model: &str,
    language: Option<&str>,
    models_dir: &std::path::Path,
    keep_source: bool,
) -> Result<PathBuf, ConfigSetError> {
    // Cloud engines (Soniox, Deepgram, xAI, AssemblyAI) have no installed model to select.
    let Some(parsed) = parse_engine(engine) else {
        return Err(ConfigSetError::UnknownEngine(engine.to_string()));
    };
    if crate::model_catalog::is_retired_onnx_engine(engine) {
        return Err(ConfigSetError::IncompatibleModel(format!(
            "{engine} ONNX support was removed in voxtype 2.0. Use `voxtype setup migrate` or choose a 2.0 GGUF model. Config unchanged."
        )));
    }
    if !crate::model_catalog::CATALOG_ENGINES.contains(&engine) {
        return Err(ConfigSetError::IncompatibleModel(format!(
            "select-model selects a downloaded model, and {engine} has none. Use `voxtype config set engine {engine}`. Config unchanged."
        )));
    }
    if language.is_some() && engine != "gguf" {
        return Err(ConfigSetError::IncompatibleModel(
            "--language is only supported for a GGUF selection. Config unchanged.".into(),
        ));
    }
    if !engine_feature_compiled(engine) {
        return Err(ConfigSetError::EngineNotCompiled {
            engine: engine.to_string(),
            hint: engine_not_compiled_hint(parsed),
        });
    }
    let mut editor = ConfigEditor::load_from_path(path)?;
    let existing = editor.candidate_config()?;
    let ctranslate2 = engine == "whisper"
        && existing.whisper.effective_mode() == crate::config::WhisperMode::Ctranslate2;
    if !ctranslate2 {
        crate::model_selection::validate_ready_in(engine, model, models_dir)
            .and_then(|()| {
                if matches!(engine, "gguf" | "parakeet" | "cohere") {
                    Ok(())
                } else {
                    crate::model_selection::validate_installed_in(engine, model, models_dir)
                }
            })
            .and_then(|()| crate::model_selection::validate_worker(engine, model))
            .map_err(ConfigSetError::IncompatibleModel)?;
    }

    editor.set_string(engine, "model", model);
    if let Some(language) = language {
        editor.set_string("gguf", "language", language);
    }
    if engine == "gguf" {
        let metadata = std::path::Path::new(model)
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(crate::setup::model::find_pending_gguf_model);
        if let Some(metadata) = metadata {
            editor.set_string("gguf", "architecture", metadata.arch);
            // Keep explicit compatible language hints, including when switching
            // checkpoints. An incompatible explicit hint is rejected below.
            if editor.get_string("gguf", "language").is_none() {
                editor.set_string(
                    "gguf",
                    "language",
                    metadata.languages.first().copied().unwrap_or("auto"),
                );
            }
        }
    }
    if keep_source {
        // Only the local setup changes; the flipper and the engine in use
        // stay where they are (the settings panel selecting a local model
        // while dictating through the cloud).
        let source = editor.candidate_config()?.dictation_source();
        fill_dictation_slots(&mut editor)?;
        editor.set_string("dictation", "local_engine", engine);
        if editor.get_string("dictation", "source").is_none() {
            editor.set_string("dictation", "source", source.name());
        }
        sync_legacy_engine(&mut editor)?;
    } else {
        editor.set_string("", "engine", engine);
        sync_dictation_to_engine(&mut editor, engine);
    }
    let candidate = editor.candidate_config()?;
    crate::model_selection::validate_config_backend(&candidate)
        .map_err(ConfigSetError::IncompatibleModel)?;
    editor.save()?;
    Ok(editor.path().to_path_buf())
}

/// Outcome of a successful generic set: what was written and where.
#[derive(Debug, Clone)]
pub struct SetOutcome {
    /// The dotted key as the user would type it — for a map entry that's the
    /// concrete path (`text.replacements.btw`), not the schema placeholder.
    pub key: String,
    pub value: TypedValue,
    pub path: PathBuf,
    pub restart_required: bool,
    /// Set when the write succeeded but left a feature switched on that
    /// cannot run, with the fix. The value is still written: refusing it
    /// would break scripts that set the key before installing the model.
    pub warning: Option<String>,
    /// False when there was nothing to do: an unset of a key the file
    /// doesn't contain. The file is left untouched in that case.
    pub changed: bool,
}

/// The LARD problem a write should be warned about, if any.
///
/// `before` is the problem the config had before the edit. A write to one of
/// the LARD keys always reports what is wrong. Any other write reports it only
/// when it changed the answer (turning an engine's language to `auto`, say),
/// so unrelated settings do not nag about it.
///
/// Setting `text.language` to something the engine's language or the model
/// overrides is reported too: the write succeeds and changes nothing, and
/// saying so beats two settings that silently disagree.
fn lard_warning(
    key: &str,
    before: Option<crate::setup::lard::Problem>,
    editor: &ConfigEditor,
) -> Option<String> {
    let candidate = editor.candidate_config().ok()?;
    let lard = crate::setup::lard::problem(&candidate).and_then(|after| {
        let lard_key = matches!(key, "text.lard_disfluency" | "text.lard_model_path");
        (lard_key || before.as_ref() != Some(&after)).then(|| after.summary())
    });
    let unused = (key == "text.language")
        .then(|| candidate.text_language_conflict())
        .flatten();
    match (unused, lard) {
        (Some(unused), Some(lard)) => Some(format!("{unused}. {lard}")),
        (unused, lard) => unused.or(lard),
    }
}

/// The whisper-cli problem a write to the Whisper mode, the cli path or the
/// engine leaves behind, with its fix (Omarchy #18694). The value is still
/// written, as with LARD: a script may set the mode before installing.
fn whisper_cli_warning(key: &str, editor: &ConfigEditor) -> Option<String> {
    if !matches!(key, "engine" | "whisper.mode" | "whisper.whisper_cli_path") {
        return None;
    }
    let candidate = editor.candidate_config().ok()?;
    if candidate.engine != crate::config::TranscriptionEngine::Whisper {
        return None;
    }
    let problem = crate::transcribe::cli::cli_mode_problem(&candidate.whisper)?;
    Some(format!(
        "{problem}. {}",
        crate::transcribe::cli::MISSING_CLI_FIX
    ))
}

/// The CTranslate2 problem a write to the Whisper mode, model, options, or
/// engine leaves behind. The value is still written, matching `whisper_cli_warning`.
fn whisper_ctranslate2_warning(key: &str, editor: &ConfigEditor) -> Option<String> {
    if !matches!(
        key,
        "engine"
            | "whisper.mode"
            | "whisper.model"
            | "whisper.ctranslate2_compute_type"
            | "whisper.streaming"
            | "whisper.gpu_isolation"
            | "whisper.gpu_device"
            | "whisper.flash_attention"
            | "whisper.context_window_optimization"
            | "whisper.threads"
    ) {
        return None;
    }
    let candidate = editor.candidate_config().ok()?;
    if candidate.engine != crate::config::TranscriptionEngine::Whisper
        || candidate.whisper.effective_mode() != crate::config::WhisperMode::Ctranslate2
    {
        return None;
    }
    crate::model_selection::validate_ctranslate2_config(&candidate.whisper).err()
}

fn join_warnings(parts: impl IntoIterator<Item = Option<String>>) -> Option<String> {
    let joined: Vec<String> = parts.into_iter().flatten().collect();
    (!joined.is_empty()).then(|| joined.join(". "))
}

/// Write warnings, joined.
fn write_warning(
    key: &str,
    lard_before: Option<crate::setup::lard::Problem>,
    editor: &ConfigEditor,
) -> Option<String> {
    join_warnings([
        lard_warning(key, lard_before, editor),
        whisper_cli_warning(key, editor),
        whisper_ctranslate2_warning(key, editor),
    ])
}

/// The LARD problem of the config an editor holds, before it is edited.
fn lard_problem(editor: &ConfigEditor) -> Option<crate::setup::lard::Problem> {
    crate::setup::lard::problem(&editor.candidate_config().ok()?)
}

/// Look up `key` in the allowlist and reject it if its engine feature is
/// missing from this build.
fn lookup(key: &str) -> Result<Found, ConfigSetError> {
    let found = schema::find_key(key).ok_or_else(|| ConfigSetError::UnknownKey(key.to_string()))?;
    let spec = found.spec();
    if let Some(feature) = spec.requires_feature {
        if !schema::feature_compiled(feature) {
            return Err(ConfigSetError::KeyFeatureNotCompiled {
                key: spec.key,
                feature,
            });
        }
    }
    Ok(found)
}

/// Fill in an unset `local_engine` or `cloud_engine` from the legacy
/// `engine` key before the first write to `[dictation]`, so flipping to the
/// other source can always flip back to the engine the user had.
fn fill_dictation_slots(editor: &mut ConfigEditor) -> Result<(), ConfigSetError> {
    use crate::config::DictationSource;
    let before = editor.candidate_config()?;
    for source in [DictationSource::Local, DictationSource::Cloud] {
        let field = source.engine_key().trim_start_matches("dictation.");
        if editor.get_string("dictation", field).is_none() {
            if let Some(engine) = before.setup_engine(source) {
                editor.set_string("dictation", field, engine.name());
            }
        }
    }
    Ok(())
}

/// Keep the legacy `engine` key naming the engine plain dictation runs, so
/// an older voxtype reading this file, and anything else that reads the
/// key itself, still sees the active engine. Whisper's mode is left alone.
fn sync_legacy_engine(editor: &mut ConfigEditor) -> Result<(), ConfigSetError> {
    let candidate = editor.candidate_config()?;
    let active = candidate.engine.name();
    let current = editor.get_string("", "engine");
    if current.as_deref().unwrap_or("whisper") != active {
        editor.set_string("", "engine", active);
    }
    Ok(())
}

/// After `engine` was written: when the file has a `[dictation]` table,
/// make that engine its source's engine and the active source, so picking
/// an engine still switches dictation to it.
pub fn sync_dictation_to_engine(editor: &mut ConfigEditor, name: &str) {
    use crate::config::SetupEngine;
    if editor.raw_table("dictation").is_none() {
        return;
    }
    let remote =
        name == "whisper" && editor.get_string("whisper", "mode").as_deref() == Some("remote");
    let setup = if remote {
        SetupEngine::Remote
    } else {
        match SetupEngine::parse(name) {
            Some(setup) => setup,
            None => return,
        }
    };
    let source = setup.source();
    let field = source.engine_key().trim_start_matches("dictation.");
    editor.set_string("dictation", field, setup.name());
    editor.set_string("dictation", "source", source.name());
}

/// `dictation.source`, `dictation.local_engine`, `dictation.cloud_engine`.
fn set_dictation_key(path: PathBuf, found: Found, raw: &str) -> Result<SetOutcome, ConfigSetError> {
    use crate::config::{validate_setup_engine, DictationSource, SetupEngine};
    let spec = found.spec();
    let value = schema::validate_value(spec, raw)?;
    let source_of = |field: &str| match field {
        "local_engine" => Some(DictationSource::Local),
        "cloud_engine" => Some(DictationSource::Cloud),
        _ => None,
    };
    if let Some(source) = source_of(spec.field) {
        let engine =
            validate_setup_engine(source, raw).map_err(ConfigSetError::IncompatibleModel)?;
        if let SetupEngine::Engine(engine) = engine {
            if !engine.info().compiled {
                return Err(ConfigSetError::EngineNotCompiled {
                    engine: engine.name().to_string(),
                    hint: engine_not_compiled_hint(engine),
                });
            }
        }
    }

    let mut editor = ConfigEditor::load_from_path(path)?;
    fill_dictation_slots(&mut editor)?;
    let written = match source_of(spec.field) {
        Some(_) => SetupEngine::parse(raw)
            .map(SetupEngine::name)
            .unwrap_or(raw),
        None => raw.trim(),
    }
    .to_ascii_lowercase();
    editor.set_string("dictation", spec.field, &written);
    sync_legacy_engine(&mut editor)?;
    let candidate = editor.candidate_config()?;
    let warning = (candidate.dictation_source() == DictationSource::Cloud
        && !candidate.setup_configured(DictationSource::Cloud))
    .then(|| {
        format!(
            "Cloud is selected, but dictation stays local until a cloud engine is set. {}",
            crate::config::cloud_not_configured()
        )
    });
    editor.save()?;
    Ok(SetOutcome {
        key: found.dotted_key(),
        value,
        path: editor.path().to_path_buf(),
        restart_required: spec.restart_required,
        warning,
        changed: true,
    })
}

/// `profiles.<name>.<field>`: one setting of a profile. Writing to a
/// profile that does not exist creates it.
fn set_profile_key(
    path: PathBuf,
    profile: &schema::ProfileKey,
    raw: &str,
) -> Result<SetOutcome, ConfigSetError> {
    use crate::config::{ProfileEngine, SetupEngine};
    let Some(spec) = profile.field else {
        return Err(ConfigSetError::Profile(format!(
            "Set one field of the profile, for example `voxtype config set {}.engine local`",
            profile.table()
        )));
    };
    let mut value = schema::validate_value(spec, raw)?;
    if spec.field == "engine" {
        let engine = ProfileEngine::parse(raw).map_err(ConfigSetError::Profile)?;
        if let ProfileEngine::Engine(SetupEngine::Engine(engine)) = engine {
            if !engine.info().compiled {
                return Err(ConfigSetError::EngineNotCompiled {
                    engine: engine.name().to_string(),
                    hint: engine_not_compiled_hint(engine),
                });
            }
        }
        value = schema::TypedValue::Str(raw.trim().to_ascii_lowercase());
    }
    let mut editor = ConfigEditor::load_from_path(path)?;
    let table = profile.table();
    match &value {
        schema::TypedValue::Bool(b) => editor.set_bool(&table, spec.field, *b),
        schema::TypedValue::Int(n) => editor.set_int(&table, spec.field, *n),
        schema::TypedValue::Float(f) => editor.set_float(&table, spec.field, *f),
        schema::TypedValue::Str(text) => editor.set_string(&table, spec.field, text),
        schema::TypedValue::StringList(items) => editor.set_string_list(&table, spec.field, items),
    }
    // A profile whose engine cannot run is still written (it may be set up
    // next), but the warning says what a recording with it will do.
    let warning = editor
        .candidate_config()?
        .for_profile(&profile.name)
        .err()
        .map(|why| format!("{why}. Recordings with this profile use plain dictation's setup until that is fixed."));
    editor.save()?;
    Ok(SetOutcome {
        key: profile.dotted_key(),
        value,
        path: editor.path().to_path_buf(),
        restart_required: spec.restart_required,
        warning,
        changed: true,
    })
}

/// `profiles.<name>` (the whole profile) or `profiles.<name>.<field>`.
fn unset_profile_key(
    path: PathBuf,
    profile: &schema::ProfileKey,
) -> Result<SetOutcome, ConfigSetError> {
    let mut editor = ConfigEditor::load_from_path(path)?;
    let changed = match profile.field {
        Some(spec) => editor.remove_key(&profile.table(), spec.field),
        None => editor.remove_key("profiles", &profile.name),
    };
    if changed {
        editor.save()?;
    }
    Ok(SetOutcome {
        key: profile.dotted_key(),
        value: TypedValue::Str(String::new()),
        path: editor.path().to_path_buf(),
        restart_required: false,
        warning: None,
        changed,
    })
}

/// Rename a profile, keeping its settings, and point any
/// `[hotkey.profile_modifiers]` entry that named it at the new name.
pub fn rename_profile(path: PathBuf, old: &str, new: &str) -> Result<PathBuf, ConfigSetError> {
    for name in [old, new] {
        if !schema::valid_profile_name(name) {
            return Err(ConfigSetError::Profile(format!(
                "Profile name '{name}' can only hold letters, digits, - and _"
            )));
        }
    }
    let mut editor = ConfigEditor::load_from_path(path)?;
    let Some(table) = editor.raw_table(&format!("profiles.{old}")) else {
        return Err(ConfigSetError::Profile(format!(
            "There is no profile '{old}'"
        )));
    };
    if old == new {
        return Ok(editor.path().to_path_buf());
    }
    if editor.raw_table(&format!("profiles.{new}")).is_some() {
        return Err(ConfigSetError::Profile(format!(
            "A profile named '{new}' already exists"
        )));
    }
    editor.overlay_table(&format!("profiles.{new}"), &table);
    editor.remove_key("profiles", old);
    if let Some(modifiers) = editor.raw_table("hotkey.profile_modifiers") {
        let keys: Vec<String> = modifiers
            .iter()
            .filter(|(_, item)| item.as_str() == Some(old))
            .map(|(key, _)| key.to_string())
            .collect();
        for key in keys {
            editor.set_string("hotkey.profile_modifiers", &key, new);
        }
    }
    editor.save()?;
    Ok(editor.path().to_path_buf())
}

/// Set any allowlisted key in the config file at `path`.
///
/// `engine` is routed to [`set_engine`] so its long-standing error messages
/// and exit codes are unchanged.
pub fn set_key(path: PathBuf, key: &str, raw: &str) -> Result<SetOutcome, ConfigSetError> {
    if let Some(profile) = schema::find_profile_key(key).map_err(ConfigSetError::Profile)? {
        return set_profile_key(path, &profile, raw);
    }
    if key == "engine" {
        let written = set_engine(path, raw)?;
        let warning = ConfigEditor::load_from_path(written.clone())
            .ok()
            .and_then(|editor| {
                join_warnings([
                    whisper_cli_warning("engine", &editor),
                    whisper_ctranslate2_warning("engine", &editor),
                ])
            });
        return Ok(SetOutcome {
            key: "engine".to_string(),
            value: TypedValue::Str(raw.to_string()),
            path: written,
            restart_required: true,
            warning,
            changed: true,
        });
    }

    let found = lookup(key)?;
    if found.spec().table == "dictation"
        && matches!(
            found.spec().field,
            "source" | "local_engine" | "cloud_engine"
        )
    {
        return set_dictation_key(path, found, raw);
    }
    let spec = found.spec();
    let value = schema::validate_value(spec, raw)?;

    if let Some(engine) = key
        .strip_suffix(".model")
        .filter(|e| matches!(*e, "parakeet" | "cohere"))
    {
        crate::model_selection::validate_ready(engine, raw)
            .map_err(ConfigSetError::IncompatibleModel)?;
    }

    let mut editor = ConfigEditor::load_from_path(path)?;
    let lard_before = lard_problem(&editor);
    schema::apply(&mut editor, &found, &value);
    if key == "hotkey.additional_keys" {
        // Normalize array shorthand `key = ["INSERT", "RIGHTALT"]` to its
        // primary string key so the written `additional_keys` isn't polluted
        // by the stale array tail on reload.
        if let Some(primary) = editor
            .get_string_list("hotkey", "key")
            .and_then(|mut list| list.drain(..).next())
        {
            editor.set_string("hotkey", "key", &primary);
        }
    }
    if key == "gguf.model" {
        if let Some(metadata) =
            crate::setup::model::find_pending_gguf_model(raw).filter(|entry| entry.runnable)
        {
            editor.set_string("gguf", "architecture", metadata.arch);
            editor.set_string(
                "gguf",
                "language",
                metadata.languages.first().copied().unwrap_or("auto"),
            );
        }
    }
    if matches!(key, "parakeet.model" | "parakeet.streaming") {
        let model = editor
            .get_string("parakeet", "model")
            .unwrap_or_else(|| crate::model_catalog::default_model("parakeet").into());
        let streaming = editor.get_bool("parakeet", "streaming").unwrap_or_else(|| {
            editor
                .get_string("parakeet", "streaming")
                .and_then(|s| crate::config::ParakeetStreamingMode::parse(&s))
                .is_some_and(|m| m.is_enabled())
        });
        crate::model_selection::validate_mode("parakeet", &model, streaming)
            .map_err(ConfigSetError::IncompatibleModel)?;
    }
    if key.starts_with("gguf.") {
        let candidate = editor.candidate_config()?;
        let gguf = candidate.gguf.as_ref().ok_or_else(|| {
            ConfigSetError::IncompatibleModel("[gguf] config section is missing".into())
        })?;
        crate::model_selection::validate_gguf_choice(
            &gguf.model,
            &gguf.architecture,
            &gguf.language,
            gguf.streaming,
        )
        .map_err(ConfigSetError::IncompatibleModel)?;
        crate::model_selection::validate_ready("gguf", &gguf.model)
            .map_err(ConfigSetError::IncompatibleModel)?;
    }
    editor.save()?;

    Ok(SetOutcome {
        key: found.dotted_key(),
        value,
        path: editor.path().to_path_buf(),
        restart_required: spec.restart_required,
        warning: write_warning(spec.key, lard_before, &editor),
        changed: true,
    })
}

/// Remove an allowlisted key from the config file, falling back to its
/// built-in default.
///
/// Removing a key that isn't present succeeds without writing the file, and
/// reports `changed: false` so the caller can say so instead of claiming it
/// removed something.
pub fn unset_key(path: PathBuf, key: &str) -> Result<SetOutcome, ConfigSetError> {
    if let Some(profile) = schema::find_profile_key(key).map_err(ConfigSetError::Profile)? {
        return unset_profile_key(path, &profile);
    }
    let found = lookup(key)?;
    let spec = found.spec();
    let (table, field) = found.target();

    let mut editor = ConfigEditor::load_from_path(path)?;
    let lard_before = lard_problem(&editor);
    let mut changed = editor.remove_key(table, field);
    if key == "hotkey.additional_keys" {
        if let Some(list) = editor.get_string_list("hotkey", "key") {
            if list.len() > 1 {
                editor.set_string("hotkey", "key", &list[0]);
                changed = true;
            }
        }
    }
    if changed {
        editor.save()?;
    }

    Ok(SetOutcome {
        key: found.dotted_key(),
        value: TypedValue::Str(String::new()),
        path: editor.path().to_path_buf(),
        restart_required: changed && spec.restart_required,
        warning: if changed {
            write_warning(spec.key, lard_before, &editor)
        } else {
            None
        },
        changed,
    })
}

/// Merge `(from, to)` pairs into `[text.replacements]`, overwriting existing
/// keys with the same spoken form. Writes once and preserves comments.
pub fn merge_replacements(
    path: PathBuf,
    pairs: &[(String, String)],
) -> Result<PathBuf, ConfigSetError> {
    let spec = schema::CONFIG_KEYS
        .iter()
        .find(|s| s.table == schema::REPLACEMENTS_TABLE)
        .expect("text.replacements is in the schema allowlist");
    let mut editor = ConfigEditor::load_from_path(path)?;
    for (from, to) in pairs {
        let found = schema::Found::MapEntry {
            spec,
            entry: from.clone(),
        };
        schema::apply(&mut editor, &found, &schema::TypedValue::Str(to.clone()));
    }
    editor.save()?;
    Ok(editor.path().to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;
    use strum::IntoEnumIterator;

    /// ENGINE_NAMES is a deliberate subset of the enum; this pins both
    /// directions so a new TranscriptionEngine variant must either be added
    /// to the list or join the documented exclusions below.
    #[test]
    fn engine_names_track_the_enum() {
        for name in ENGINE_NAMES {
            assert!(
                parse_engine(name).is_some(),
                "{name} in ENGINE_NAMES is not a TranscriptionEngine variant"
            );
        }
        let excluded: Vec<&&str> = TranscriptionEngine::names()
            .iter()
            .filter(|n| !ENGINE_NAMES.contains(n))
            .collect();
        assert_eq!(
            excluded,
            [&"soniox", &"voxtype-cloud"],
            "new engine variants must be added to ENGINE_NAMES or documented as excluded"
        );
    }

    fn temp_config(contents: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let mut f = fs::File::create(&path).unwrap();
        f.write_all(contents.as_bytes()).unwrap();
        (dir, path)
    }

    #[test]
    fn generic_gguf_streaming_rejection_preserves_config_bytes() {
        let original = r#"# keep this exact comment
engine = "gguf"

[gguf]
model = "/models/moonshine-base-Q8_0.gguf"
architecture = "moonshine"
language = "en"
streaming = false # offline is intentional
"#;
        let (_dir, path) = temp_config(original);
        let error = set_key(path.clone(), "gguf.streaming", "true").unwrap_err();
        assert!(error.to_string().contains("offline only"), "{error}");
        assert_eq!(fs::read_to_string(path).unwrap(), original);
    }

    #[test]
    fn moonshine_streaming_gguf_accepts_streaming_true() {
        let dir = tempfile::tempdir().unwrap();
        let model_path = dir.path().join("moonshine-streaming-small-Q8_0.gguf");
        let checkpoint =
            crate::setup::model::find_gguf_model("moonshine-streaming-small-Q8_0.gguf").unwrap();
        let mut model_file = fs::File::create(&model_path).unwrap();
        model_file.write_all(b"GGUF").unwrap();
        model_file.set_len(checkpoint.size).unwrap();

        let original = format!(
            "# keep this exact comment\nengine = \"gguf\"\n\n[gguf]\nmodel = {:?}\narchitecture = \"moonshine_streaming\"\nlanguage = \"en\"\nstreaming = false # enable live streaming\n",
            model_path.to_str().unwrap()
        );
        let config_path = dir.path().join("config.toml");
        fs::write(&config_path, &original).unwrap();

        let outcome = set_key(config_path.clone(), "gguf.streaming", "true").unwrap();
        assert_eq!(outcome.key, "gguf.streaming");
        assert!(outcome.changed);
        let updated = fs::read_to_string(&config_path).unwrap();
        assert!(updated.contains("# keep this exact comment"), "{updated}");
        assert!(updated.contains("streaming = true"), "{updated}");
    }

    #[test]
    fn generic_gguf_missing_weights_preserve_config_bytes() {
        let original = r#"# explicit legacy choice stays untouched
engine = "whisper"
[whisper]
model = "base.en"
[gguf]
model = "/nonexistent/voxtype/Qwen3-ASR-0.6B-Q8_0.gguf"
architecture = "qwen3_asr"
language = "en"
"#;
        let (_dir, path) = temp_config(original);
        let error = set_engine(path.clone(), "gguf").unwrap_err();
        assert!(
            error.to_string().contains("missing or incomplete"),
            "{error}"
        );
        assert_eq!(fs::read_to_string(path).unwrap(), original);
    }

    #[test]
    fn generic_gguf_unsupported_backend_preserves_config_bytes() {
        let original = r#"engine = "whisper"
[whisper]
model = "base.en"
[gguf]
model = "/models/Qwen3-ASR-0.6B-Q8_0.gguf"
architecture = "qwen3_asr"
language = "en"
gguf_backend = "cpu"
"#;
        let (_dir, path) = temp_config(original);
        let error = set_key(path.clone(), "gguf.gguf_backend", "opencl").unwrap_err();
        assert!(error.to_string().contains("not a valid"), "{error}");
        assert_eq!(fs::read_to_string(path).unwrap(), original);
    }

    #[test]
    fn parse_engine_accepts_known_names() {
        for engine in TranscriptionEngine::iter() {
            let name = engine.name();
            assert!(parse_engine(name).is_some(), "should accept '{}'", name);
        }
    }

    /// Pins the user-facing error message to the enum so a new variant can't
    /// land without showing up in `voxtype config set engine <bogus>` output.
    /// Caught the post-#476 drift where `soniox` was missing from this list.
    #[test]
    fn unknown_engine_error_lists_every_variant() {
        let display = format!("{}", ConfigSetError::UnknownEngine("bogus".to_string()));
        for engine in TranscriptionEngine::iter() {
            assert!(
                display.contains(engine.name()),
                "ConfigSetError::UnknownEngine display is missing variant '{}': {}",
                engine.name(),
                display
            );
        }
    }

    #[test]
    fn parse_engine_rejects_unknown() {
        assert!(parse_engine("nope").is_none());
        assert!(parse_engine("Whisper").is_none(), "case-sensitive");
        assert!(parse_engine("").is_none());
    }

    #[test]
    fn engine_feature_whisper_always_compiled() {
        assert!(engine_feature_compiled("whisper"));
    }

    #[test]
    fn engine_feature_unknown_returns_false() {
        assert!(!engine_feature_compiled("not-a-real-engine"));
    }

    #[test]
    fn explicit_unsupported_checkpoint_is_rejected_without_writing() {
        for (engine, legacy) in [
            ("parakeet", "parakeet-tdt-0.6b-v2"),
            ("cohere", "cohere-transcribe-int8"),
        ] {
            let source = "# preserve\nengine = \"whisper\"\n";
            let (_dir, path) = temp_config(source);
            let result = set_key(path.clone(), &format!("{engine}.model"), legacy);
            assert!(
                result.is_err(),
                "unsupported explicit {engine} ONNX selection must fail"
            );
            let message = result.unwrap_err().to_string();
            assert!(
                message.contains("ONNX") && message.contains("GGUF"),
                "{message}"
            );
            assert_eq!(fs::read_to_string(path).unwrap(), source);
        }
    }

    #[test]
    fn first_engine_selection_requires_an_installed_compatible_model() {
        for engine in ["cohere", "parakeet"] {
            if !engine_feature_compiled(engine) {
                continue;
            }
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config.toml");
            let models = dir.path().join("models");
            let error = set_engine_with_models(path.clone(), engine, &models).unwrap_err();
            assert!(
                matches!(error, ConfigSetError::IncompatibleModel(_)),
                "{engine}: {error}"
            );
            assert!(!path.exists(), "failed selection must not create config");
        }
    }

    #[test]
    fn selecting_existing_legacy_engine_preserves_bytes() {
        for (engine, model) in [
            ("cohere", "cohere-transcribe-q4f16"),
            ("parakeet", "/models/parakeet-migraphx"),
        ] {
            if !engine_feature_compiled(engine) {
                continue;
            }
            let source = format!("# Keep my legacy setup\nengine = \"{engine}\"\n\n[{engine}]\nmodel = \"{model}\" # pinned\nthreads = 6\non_demand_loading = true\n");
            let (_dir, path) = temp_config(&source);
            let models = _dir.path().join("models");
            let result = set_engine_with_models(path.clone(), engine, &models);
            if let Err(error) = result {
                assert!(matches!(error, ConfigSetError::IncompatibleModel(_)));
            }
            assert_eq!(fs::read_to_string(&path).unwrap(), source);
            assert_eq!(
                crate::config::load_config(Some(&path))
                    .unwrap()
                    .model_name(),
                model
            );
        }
    }

    #[test]
    fn schema_setting_seeds_same_default_as_engine_selection() {
        for engine in ["cohere", "parakeet"] {
            if !engine_feature_compiled(engine) {
                continue;
            }
            let (_dir, path) = temp_config("");
            set_key(path.clone(), &format!("{engine}.threads"), "2").unwrap();
            let doc: toml::Value = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(
                doc[engine]["model"].as_str(),
                Some(crate::model_catalog::default_model(engine))
            );
        }
    }

    #[test]
    fn engine_struct_defaults_agree_with_first_selection() {
        assert_eq!(
            crate::config::CohereConfig::default().model,
            crate::model_catalog::default_model("cohere")
        );
        assert_eq!(
            crate::config::ParakeetConfig::default().model,
            crate::model_catalog::default_model("parakeet")
        );
    }

    fn editor_at(path: &std::path::Path) -> ConfigEditor {
        ConfigEditor::load_from_path(path.to_path_buf()).unwrap()
    }

    /// The first write to `[dictation]` fills in the setup the legacy
    /// `engine` key named, so flipping to the cloud and back returns to it,
    /// and `engine` keeps naming the active engine for older readers.
    #[test]
    fn flipping_fills_the_setup_from_the_legacy_engine() {
        let (_dir, path) = temp_config(
            "engine = \"whisper\"\n[whisper]\nmodel = \"small\"\n[soniox]\nmodel = \"stt-rt-v3\"\n",
        );
        let out = set_key(path.clone(), "dictation.source", "cloud").unwrap();
        assert!(!out.restart_required);
        assert!(out.warning.unwrap().contains("No cloud engine"));
        let ed = editor_at(&path);
        assert_eq!(
            ed.get_string("dictation", "local_engine").as_deref(),
            Some("whisper")
        );
        assert_eq!(ed.get_string("dictation", "cloud_engine"), None);
        // Nothing cloud yet: still whisper.
        assert_eq!(ed.get_string("", "engine").as_deref(), Some("whisper"));

        let out = set_key(path.clone(), "dictation.cloud_engine", "soniox").unwrap();
        assert!(out.warning.is_none());
        let ed = editor_at(&path);
        assert_eq!(ed.get_string("", "engine").as_deref(), Some("soniox"));
        assert_eq!(
            crate::config::load_config(Some(&path)).unwrap().engine,
            TranscriptionEngine::Soniox
        );

        set_key(path.clone(), "dictation.source", "local").unwrap();
        let ed = editor_at(&path);
        assert_eq!(ed.get_string("", "engine").as_deref(), Some("whisper"));
        assert_eq!(
            ed.get_string("dictation", "cloud_engine").as_deref(),
            Some("soniox")
        );
    }

    #[test]
    fn setup_keys_refuse_the_other_sources_engines() {
        let (_dir, path) = temp_config("");
        let before = fs::read_to_string(&path).unwrap();
        let err = set_key(path.clone(), "dictation.cloud_engine", "whisper").unwrap_err();
        assert_eq!(err.exit_code(), 2);
        assert!(err.to_string().contains("local engine"), "{err}");
        assert!(set_key(path.clone(), "dictation.local_engine", "soniox").is_err());
        assert!(set_key(path.clone(), "dictation.source", "sideways").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), before);

        set_key(path.clone(), "dictation.cloud_engine", "Remote").unwrap();
        assert_eq!(
            editor_at(&path)
                .get_string("dictation", "cloud_engine")
                .as_deref(),
            Some("remote")
        );
    }

    /// `config set engine` (the TUI and the engine pickers) still switches
    /// dictation once the file has a `[dictation]` table.
    #[test]
    fn setting_the_engine_moves_the_setup_and_the_flipper() {
        let (_dir, path) = temp_config(
            "[dictation]\nsource = \"cloud\"\nlocal_engine = \"whisper\"\ncloud_engine = \"soniox\"\n[soniox]\nmodel = \"stt-rt-v3\"\n",
        );
        set_engine(path.clone(), "whisper").unwrap();
        let ed = editor_at(&path);
        assert_eq!(
            ed.get_string("dictation", "source").as_deref(),
            Some("local")
        );
        assert_eq!(
            crate::config::load_config(Some(&path)).unwrap().engine,
            TranscriptionEngine::Whisper
        );

        // Without a [dictation] table nothing new is written.
        let (_dir, path) = temp_config("");
        set_engine(path.clone(), "whisper").unwrap();
        assert!(editor_at(&path).raw_table("dictation").is_none());
    }

    #[test]
    fn profile_fields_are_set_created_and_unset() {
        let (_dir, path) = temp_config("[profiles.slack]\npost_process_command = \"cat\"\n");
        let out = set_key(path.clone(), "profiles.cs.engine", "Whisper").unwrap();
        assert!(!out.restart_required);
        assert_eq!(out.key, "profiles.cs.engine");
        set_key(path.clone(), "profiles.cs.language", "cs").unwrap();
        set_key(path.clone(), "profiles.cs.streaming", "false").unwrap();
        let config = crate::config::load_config(Some(&path)).unwrap();
        let cs = config.get_profile("cs").unwrap();
        assert_eq!(cs.engine.as_deref(), Some("whisper"));
        assert_eq!(cs.language.as_deref(), Some("cs"));
        assert_eq!(cs.streaming, Some(false));
        assert_eq!(
            config
                .get_profile("slack")
                .unwrap()
                .post_process_command
                .as_deref(),
            Some("cat")
        );

        // A cloud profile with no cloud is written, with a warning.
        let out = set_key(path.clone(), "profiles.away.engine", "cloud").unwrap();
        assert!(out.warning.unwrap().contains("No cloud engine"));

        let before = fs::read_to_string(&path).unwrap();
        for (key, value) in [
            ("profiles.cs.engine", "bogus"),
            ("profiles.cs.streaming", "maybe"),
            ("profiles.cs.colour", "red"),
            ("profiles.bad name.engine", "local"),
            ("profiles.cs", "local"),
        ] {
            let err = set_key(path.clone(), key, value).unwrap_err();
            assert_eq!(err.exit_code(), 2, "{key}");
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), before);

        assert!(
            unset_key(path.clone(), "profiles.cs.language")
                .unwrap()
                .changed
        );
        assert!(
            !unset_key(path.clone(), "profiles.cs.language")
                .unwrap()
                .changed
        );
        assert!(unset_key(path.clone(), "profiles.cs").unwrap().changed);
        let config = crate::config::load_config(Some(&path)).unwrap();
        assert!(config.get_profile("cs").is_none());
        assert!(config.get_profile("slack").is_some());
    }

    #[test]
    fn renaming_a_profile_keeps_it_and_its_modifier() {
        let (_dir, path) = temp_config(
            "[hotkey.profile_modifiers]\nRIGHTSHIFT = \"cs\"\nRIGHTALT = \"slack\"\n\
             [profiles.cs]\nengine = \"whisper\"\nlanguage = \"cs\"\n[profiles.slack]\noutput_mode = \"paste\"\n",
        );
        rename_profile(path.clone(), "cs", "czech").unwrap();
        let config = crate::config::load_config(Some(&path)).unwrap();
        assert!(config.get_profile("cs").is_none());
        assert_eq!(
            config.get_profile("czech").unwrap().language.as_deref(),
            Some("cs")
        );
        let ed = editor_at(&path);
        assert_eq!(
            ed.get_string("hotkey.profile_modifiers", "RIGHTSHIFT")
                .as_deref(),
            Some("czech")
        );
        assert_eq!(
            ed.get_string("hotkey.profile_modifiers", "RIGHTALT")
                .as_deref(),
            Some("slack")
        );
        for (old, new) in [("missing", "x"), ("czech", "slack"), ("czech", "no good")] {
            assert_eq!(
                rename_profile(path.clone(), old, new)
                    .unwrap_err()
                    .exit_code(),
                2
            );
        }
    }

    /// `select-model --keep-source` changes the local setup only, so the
    /// cloud keeps dictating.
    #[test]
    fn keep_source_leaves_the_cloud_in_use() {
        let models = tempfile::tempdir().unwrap();
        let model = models.path().join("my-finetune.bin");
        let (_dir, path) = temp_config("engine = \"soniox\"\n[soniox]\nmodel = \"stt-rt-v3\"\n");
        fs::write(&model, [b"lmgg".as_slice(), &[0u8; 44]].concat()).unwrap();
        let custom = model.to_str().unwrap();
        select_model_in(path.clone(), "whisper", custom, None, models.path(), true).unwrap();
        let config = crate::config::load_config(Some(&path)).unwrap();
        assert_eq!(config.engine, TranscriptionEngine::Soniox);
        assert_eq!(
            config.dictation_source(),
            crate::config::DictationSource::Cloud
        );
        assert_eq!(config.dictation.local_engine.as_deref(), Some("whisper"));
        assert_eq!(
            config
                .for_source(crate::config::DictationSource::Local)
                .unwrap()
                .whisper
                .model,
            custom
        );
    }

    #[test]
    fn set_engine_rejects_unknown_name() {
        let (_dir, path) = temp_config("");
        let err = set_engine(path, "fakeengine").unwrap_err();
        match err {
            ConfigSetError::UnknownEngine(n) => assert_eq!(n, "fakeengine"),
            other => panic!("expected UnknownEngine, got {:?}", other),
        }
    }

    /// Deepgram has no model catalog, so selecting it writes no table, and a
    /// config with none runs on `DeepgramConfig`'s defaults.
    #[test]
    fn selecting_deepgram_needs_no_table() {
        let (_dir, path) = temp_config("");
        fs::write(&path, crate::config::default_config_content()).unwrap();
        set_engine(path.clone(), "deepgram").expect("set deepgram");
        let config = crate::config::load_config(Some(&path)).unwrap();
        assert_eq!(config.engine, crate::config::TranscriptionEngine::Deepgram);
        assert_eq!(config.model_name(), crate::config::DEEPGRAM_DEFAULT_MODEL);
        assert_eq!(
            config.active_language(),
            Some(crate::config::DEEPGRAM_DEFAULT_LANGUAGE)
        );
        assert!(config.streaming_enabled());
    }

    /// A cloud engine has no model catalog, so selecting it needs no model,
    /// and select-model points at `config set engine` instead.
    #[test]
    fn selecting_xai_needs_no_model() {
        let (_dir, path) = temp_config("");
        fs::write(&path, crate::config::default_config_content()).unwrap();
        set_engine(path.clone(), "xai").expect("set xai");
        let config = crate::config::load_config(Some(&path)).unwrap();
        assert_eq!(config.engine.name(), "xai");
        assert_eq!(config.model_name(), "grok-stt");

        let models = tempfile::tempdir().unwrap();
        let before = fs::read_to_string(&path).unwrap();
        let error = select_model_in(path.clone(), "xai", "grok-stt", None, models.path(), false)
            .unwrap_err()
            .to_string();
        assert!(error.contains("voxtype config set engine xai"), "{error}");
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
    }

    /// A cloud engine has no model catalog, so selecting it needs no model,
    /// and select-model points at `config set engine` instead.
    #[test]
    fn selecting_assemblyai_needs_no_model() {
        let (_dir, path) = temp_config("");
        fs::write(&path, crate::config::default_config_content()).unwrap();
        set_engine(path.clone(), "assemblyai").expect("set assemblyai");
        let config = crate::config::load_config(Some(&path)).unwrap();
        assert_eq!(config.engine.name(), "assemblyai");
        assert_eq!(config.model_name(), "dictation");

        let models = tempfile::tempdir().unwrap();
        let before = fs::read_to_string(&path).unwrap();
        let error = select_model_in(
            path.clone(),
            "assemblyai",
            "dictation",
            None,
            models.path(),
            false,
        )
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("voxtype config set engine assemblyai"),
            "{error}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn set_engine_whisper_succeeds_against_full_config() {
        // Use the production default config so load_config's strict
        // deserialization passes after the write. (A bare `engine = ...`
        // file would fail validation by design — voxtype's serde struct
        // requires every top-level table to be present.)
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, crate::config::default_config_content()).unwrap();
        let written = set_engine(path.clone(), "whisper").expect("set whisper");
        assert_eq!(written, path);
        let contents = fs::read_to_string(&path).unwrap();
        assert!(
            contents.contains("engine = \"whisper\""),
            "missing engine line in {contents:?}"
        );
    }

    #[test]
    fn set_engine_preserves_comments_and_adjacent_fields() {
        // ConfigEditor's round-trip is the exact mechanism the TUI uses;
        // verify the CLI path doesn't disturb non-engine content.
        //
        // Use the production default config (which is a complete,
        // commented TOML document) and then sprinkle a custom marker
        // comment + adjacent field we expect to survive the round-trip.
        let mut base = crate::config::default_config_content();
        // Inject a marker comment near the top so we can prove comments
        // are preserved. Insert after the first newline so it lands
        // inside the document body rather than ahead of any header.
        let marker = "\n# VOXTYPE-TEST-MARKER: keep this comment\n";
        let insert_at = base.find('\n').map(|i| i + 1).unwrap_or(0);
        base.insert_str(insert_at, marker);

        let (_dir, path) = temp_config(&base);
        // Switching to whisper is always safe regardless of feature flags.
        set_engine(path.clone(), "whisper").expect("set engine");

        let after = fs::read_to_string(&path).unwrap();
        assert!(
            after.contains("# VOXTYPE-TEST-MARKER: keep this comment"),
            "marker comment lost after round-trip: {after}"
        );
        assert!(
            after.contains("engine = \"whisper\""),
            "engine not updated: {after}"
        );
        // [hotkey] table from the default config should still be present.
        assert!(
            after.contains("[hotkey]"),
            "hotkey table lost after round-trip: {after}"
        );
    }

    #[test]
    fn set_engine_in_memory_round_trip_preserves_comments() {
        // Pure ConfigEditor exercise (no full-config validation) — proves
        // that the toml_edit mutation we perform is the comment-preserving
        // one. Mirrors `round_trip_preserves_comments` in config_editor.rs.
        let (_dir, path) =
            temp_config("# top comment\nengine = \"parakeet\"\n# trailing comment\n");
        let mut ed = crate::tui::ConfigEditor::load_from_path(path).unwrap();
        ed.set_string("", "engine", "whisper");
        // We can't call ed.save() here without a full config schema, so
        // read the document directly via get_string for the round-trip
        // check.
        assert_eq!(ed.get_string("", "engine").as_deref(), Some("whisper"));
    }

    // Engines other than whisper/parakeet aren't enumerated in the default
    // feature set, so on a default `cargo test` run they'll fail the feature
    // gate. Exercise that path with a non-whisper engine and check the
    // error variant — but only if the feature isn't enabled, otherwise the
    // engine is legitimately available and this test would be misleading.
    #[test]
    fn set_engine_rejects_uncompiled_engine() {
        // Pick the first non-whisper engine whose feature is NOT compiled
        // into this test binary. Skip the test entirely if every engine is
        // compiled in (e.g. a maximalist CI build).
        let target = TranscriptionEngine::iter()
            .map(|e| e.name())
            .find(|n| *n != "whisper" && !engine_feature_compiled(n));
        let Some(name) = target else {
            eprintln!("skipping: all engine features are compiled in this build");
            return;
        };
        let (_dir, path) = temp_config("");
        let err = set_engine(path, name).unwrap_err();
        match err {
            ConfigSetError::FeatureNotCompiled(n) => assert_eq!(n, name),
            other => panic!("expected FeatureNotCompiled, got {:?}", other),
        }
    }

    // ---------------------------------------------------------------------
    // Generic set/unset
    // ---------------------------------------------------------------------

    fn full_config() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, crate::config::default_config_content()).unwrap();
        (dir, path)
    }

    fn reload(path: &std::path::Path) -> crate::config::Config {
        crate::config::load_config(Some(path)).expect("reload")
    }

    #[test]
    fn set_key_takes_streaming_commit_choices_only() {
        let (_dir, path) = full_config();
        set_key(path.clone(), "output.streaming_commit", "on_stop").unwrap();
        assert_eq!(
            reload(&path).output.streaming_commit,
            crate::config::StreamingCommit::OnStop
        );
        assert!(set_key(path.clone(), "output.streaming_commit", "true").is_err());
        set_key(path.clone(), "output.streaming_commit", "live").unwrap();
        assert_eq!(
            reload(&path).output.streaming_commit,
            crate::config::StreamingCommit::Live
        );
    }

    #[test]
    fn set_key_sets_wl_ime_type_driver_and_timeout() {
        let (_dir, path) = full_config();
        set_key(
            path.clone(),
            "output.driver_order",
            "wl-ime-type, clipboard",
        )
        .unwrap();
        set_key(path.clone(), "output.wl_ime_type_timeout_ms", "1500").unwrap();

        let cfg = reload(&path);
        assert_eq!(
            cfg.output.driver_order,
            Some(vec![
                crate::config::OutputDriver::WlImeType,
                crate::config::OutputDriver::Clipboard,
            ])
        );
        assert_eq!(cfg.output.wl_ime_type_timeout_ms, 1500);
    }

    #[test]
    fn set_key_sets_hyprland_require_original_window() {
        let (_dir, path) = full_config();
        assert!(!reload(&path).output.hyprland_require_original_window);
        set_key(
            path.clone(),
            "output.hyprland_require_original_window",
            "true",
        )
        .unwrap();
        assert!(reload(&path).output.hyprland_require_original_window);
    }

    #[test]
    fn set_key_sets_vad_streaming_check() {
        let (_dir, path) = full_config();
        assert!(!reload(&path).vad.streaming_check);
        set_key(path.clone(), "vad.streaming_check", "true").unwrap();
        assert!(reload(&path).vad.streaming_check);
    }

    #[test]
    fn set_key_sets_output_post_process_enabled() {
        let (_dir, path) = full_config();
        assert!(reload(&path).output.post_process_enabled);
        set_key(path.clone(), "output.post_process_enabled", "false").unwrap();
        assert!(!reload(&path).output.post_process_enabled);
        set_key(path.clone(), "output.post_process_enabled", "true").unwrap();
        assert!(reload(&path).output.post_process_enabled);
    }

    #[test]
    fn set_key_writes_each_scalar_type() {
        let (_dir, path) = full_config();

        set_key(path.clone(), "hotkey.enabled", "false").unwrap();
        set_key(path.clone(), "audio.max_duration_secs", "120").unwrap();
        set_key(path.clone(), "audio.feedback.volume", "0.25").unwrap();
        set_key(path.clone(), "output.mode", "clipboard").unwrap();
        set_key(path.clone(), "whisper.initial_prompt", "Voxtype, Omarchy").unwrap();

        let cfg = reload(&path);
        assert!(!cfg.hotkey.enabled);
        assert_eq!(cfg.audio.max_duration_secs, 120);
        assert_eq!(cfg.audio.feedback.volume, 0.25);
        assert_eq!(cfg.output.mode, crate::config::OutputMode::Clipboard);
        assert_eq!(
            cfg.whisper.initial_prompt.as_deref(),
            Some("Voxtype, Omarchy")
        );
    }

    /// `echo_cancel` takes its current names, and the names early 1.3.0
    /// test builds used ("aec", "off") are written as those, not refused;
    /// a config still holding an old name loads and means the same.
    #[test]
    fn echo_cancel_takes_webrtc_and_still_reads_the_old_names() {
        use crate::audio::echo_cancel::Mode;
        let (_dir, path) = full_config();
        let key = "meeting.audio.echo_cancel";
        for value in ["webrtc", "gtcrn", "disabled", "auto"] {
            set_key(path.clone(), key, value).unwrap();
            assert_eq!(reload(&path).meeting.audio.echo_cancel, value);
        }
        let out = set_key(path.clone(), key, "aec").unwrap();
        assert_eq!(out.value, TypedValue::Str("webrtc".to_string()));
        assert_eq!(reload(&path).meeting.audio.echo_cancel, "webrtc");
        set_key(path.clone(), key, "off").unwrap();
        assert_eq!(reload(&path).meeting.audio.echo_cancel, "disabled");
        assert!(set_key(path.clone(), key, "loud").is_err());

        let text = fs::read_to_string(&path).unwrap();
        fs::write(
            &path,
            text.replace("echo_cancel = \"disabled\"", "echo_cancel = \"aec\""),
        )
        .unwrap();
        let cfg = reload(&path);
        assert_eq!(cfg.meeting.audio.echo_cancel, "aec");
        assert_eq!(Mode::parse(&cfg.meeting.audio.echo_cancel), Mode::Webrtc);
    }

    /// The OSD styling keys (#501) must be reachable through `config set`,
    /// not just by hand-editing the TOML: a style package path, the
    /// development plugin_path (set and unset), and the nested [osd.frame]
    /// table.
    #[test]
    fn set_key_covers_the_osd_styling_keys() {
        let (_dir, path) = full_config();

        set_key(path.clone(), "osd.style", "~/.config/voxtype/osd/aegis-hud").unwrap();
        set_key(path.clone(), "osd.plugin_path", "~/dev/my-style").unwrap();
        set_key(path.clone(), "osd.frame.border", "accent").unwrap();
        set_key(path.clone(), "osd.frame.glow", "false").unwrap();

        let cfg = reload(&path);
        assert_eq!(cfg.osd.style, "~/.config/voxtype/osd/aegis-hud");
        assert_eq!(
            cfg.osd.plugin_path.as_deref(),
            Some(std::path::Path::new("~/dev/my-style"))
        );
        assert_eq!(cfg.osd.frame.border, "accent");
        assert!(!cfg.osd.frame.glow);

        unset_key(path.clone(), "osd.plugin_path").unwrap();
        let cfg = reload(&path);
        assert_eq!(
            cfg.osd.plugin_path, None,
            "unset must fall back to the serde default"
        );
    }

    #[test]
    fn set_key_reports_the_canonical_key_and_path() {
        let (_dir, path) = full_config();
        let out = set_key(path.clone(), "vad.threshold", "0.75").unwrap();
        assert_eq!(out.key, "vad.threshold");
        assert_eq!(out.path, path);
        assert!(out.restart_required);
        assert_eq!(out.value, TypedValue::Float(0.75));
    }

    /// Floats must not be written as quoted strings (#451) — the daemon
    /// refuses to load its own output if they are.
    #[test]
    fn set_key_writes_floats_as_toml_numbers() {
        let (_dir, path) = full_config();
        set_key(path.clone(), "vad.threshold", "0.25").unwrap();
        set_key(path.clone(), "audio.feedback.volume", "0.5").unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("threshold = 0.25"), "{}", text);
        assert!(text.contains("volume = 0.5"), "{}", text);
        assert!(!text.contains("threshold = \"0.25\""));
        assert!(!text.contains("volume = \"0.5\""));
    }

    #[test]
    fn set_key_rejects_unknown_keys() {
        let (_dir, path) = full_config();
        let err = set_key(path, "hotkey.nonexistent", "x").unwrap_err();
        assert!(matches!(err, ConfigSetError::UnknownKey(_)));
        assert_eq!(err.exit_code(), 2);
    }

    #[test]
    fn set_key_rejects_bad_values() {
        let (_dir, path) = full_config();
        for (key, value) in [
            ("hotkey.enabled", "maybe"),
            ("audio.feedback.volume", "11"),
            ("output.mode", "telepathy"),
            ("audio.max_duration_secs", "notanumber"),
        ] {
            let err = set_key(path.clone(), key, value).unwrap_err();
            assert!(
                matches!(err, ConfigSetError::BadValue(_)),
                "{} = {} gave {:?}",
                key,
                value,
                err
            );
            assert_eq!(err.exit_code(), 2);
        }
    }

    /// A rejected set must not touch the file.
    #[test]
    fn rejected_set_leaves_the_file_alone() {
        let (_dir, path) = full_config();
        let before = fs::read_to_string(&path).unwrap();
        assert!(set_key(path.clone(), "output.mode", "telepathy").is_err());
        assert!(set_key(path.clone(), "no.such.key", "1").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn set_key_rejects_keys_of_uncompiled_engines() {
        let target = ENGINE_NAMES
            .iter()
            .find(|n| **n != "whisper" && !engine_feature_compiled(n));
        let Some(engine) = target else {
            eprintln!("skipping: all engine features are compiled in this build");
            return;
        };
        let (_dir, path) = full_config();
        let key = format!("{}.on_demand_loading", engine);
        let err = set_key(path, &key, "true").unwrap_err();
        match err {
            ConfigSetError::KeyFeatureNotCompiled { feature, .. } => {
                assert_eq!(feature, *engine)
            }
            other => panic!("expected KeyFeatureNotCompiled, got {:?}", other),
        }
        assert_eq!(err.exit_code(), 2);
    }

    #[test]
    fn set_key_routes_engine_through_set_engine() {
        let (_dir, path) = full_config();
        let out = set_key(path.clone(), "engine", "whisper").unwrap();
        assert_eq!(out.key, "engine");
        assert!(fs::read_to_string(&path)
            .unwrap()
            .contains("engine = \"whisper\""));

        // Same errors as the dedicated subcommand used to produce.
        let err = set_key(path.clone(), "engine", "fakeengine").unwrap_err();
        assert!(matches!(err, ConfigSetError::UnknownEngine(_)));
        assert_eq!(err.exit_code(), 2);
    }

    /// Turning LARD on with no model still writes the key (scripts set it
    /// before installing the model) but says what is wrong and how to fix it.
    /// Omarchy #18694: `config set whisper.mode cli` without whisper-cli
    /// writes the value but says how to get out of it.
    #[test]
    fn cli_mode_without_whisper_cli_warns_and_still_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(
            &path,
            "[whisper]\nwhisper_cli_path = \"/nonexistent/voxtype-test/whisper-cli\"\n",
        )
        .unwrap();

        let out = set_key(path.clone(), "whisper.mode", "cli").unwrap();
        let warning = out.warning.expect("cli mode without the binary must warn");
        assert!(warning.contains("whisper-cpp"), "{warning}");
        assert!(
            warning.contains("voxtype config set whisper.mode local"),
            "{warning}"
        );
        assert!(fs::read_to_string(&path)
            .unwrap()
            .contains("mode = \"cli\""));

        // Pointing the path at a real file clears it.
        let cli = dir.path().join("whisper-cli");
        fs::write(&cli, "").unwrap();
        let out = set_key(
            path.clone(),
            "whisper.whisper_cli_path",
            cli.to_str().unwrap(),
        )
        .unwrap();
        assert_eq!(out.warning, None);

        let out = set_key(path, "whisper.mode", "local").unwrap();
        assert_eq!(out.warning, None);
    }

    #[test]
    fn ctranslate2_mode_warns_and_compute_type_respects_feature_gate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(
            &path,
            "engine = \"whisper\"\n[whisper]\nmodel = \"base.en\"\n",
        )
        .unwrap();

        let out = set_key(path.clone(), "whisper.mode", "ctranslate2").unwrap();
        let warning = out
            .warning
            .expect("ctranslate2 without weights or feature must warn");
        if cfg!(feature = "ctranslate2") {
            assert!(warning.contains("absolute path"), "{warning}");
        } else {
            assert!(warning.contains("--features ctranslate2"), "{warning}");
        }
        assert!(fs::read_to_string(&path)
            .unwrap()
            .contains("mode = \"ctranslate2\""));

        let res = set_key(path, "whisper.ctranslate2_compute_type", "int8");
        if cfg!(feature = "ctranslate2") {
            assert!(res.is_ok());
        } else {
            assert!(matches!(
                res,
                Err(ConfigSetError::KeyFeatureNotCompiled {
                    key: "whisper.ctranslate2_compute_type",
                    feature: "ctranslate2",
                })
            ));
        }
    }

    #[test]
    fn enabling_lard_without_a_model_warns_and_still_writes() {
        let (_dir, path) = full_config();
        set_engine(path.clone(), "whisper").unwrap();
        set_key(path.clone(), "whisper.language", "en").unwrap();

        // A path alone asks for nothing while the stage is off.
        let out = set_key(
            path.clone(),
            "text.lard_model_path",
            "/nonexistent/voxtype-test/lard.vxdf",
        )
        .unwrap();
        assert_eq!(out.warning, None);

        let out = set_key(path.clone(), "text.lard_disfluency", "true").unwrap();
        assert!(reload(&path).text.lard_disfluency);
        let warning = out.warning.expect("a missing model must be reported");
        assert!(warning.contains("/nonexistent/voxtype-test/lard.vxdf"));
        assert!(warning.contains("voxtype config set text.lard_disfluency false"));

        // Unrelated writes do not repeat it.
        let out = set_key(path.clone(), "hotkey.mode", "toggle").unwrap();
        assert_eq!(out.warning, None);

        // Asking again does.
        let out = set_key(path.clone(), "text.lard_disfluency", "true").unwrap();
        assert!(out.warning.is_some());

        let out = set_key(path.clone(), "text.lard_disfluency", "false").unwrap();
        assert_eq!(out.warning, None);
    }

    #[test]
    fn lard_warning_follows_the_model_and_the_language() {
        let (_dir, path) = full_config();
        let model = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(crate::setup::lard::SOURCE_TREE_PATH);
        set_engine(path.clone(), "whisper").unwrap();
        set_key(path.clone(), "whisper.language", "en").unwrap();
        set_key(
            path.clone(),
            "text.lard_model_path",
            model.to_str().unwrap(),
        )
        .unwrap();

        // Model present, explicit English: nothing to say.
        let out = set_key(path.clone(), "text.lard_disfluency", "true").unwrap();
        assert_eq!(out.warning, None);

        // The default model is English-only, so automatic detection changes
        // nothing: the text is still English.
        let out = set_key(path.clone(), "whisper.language", "auto").unwrap();
        assert_eq!(out.warning, None);

        // A write to another key that stops the stage running is reported
        // once, where it happens: a multilingual model on automatic.
        let out = set_key(path.clone(), "whisper.model", "large-v3-turbo").unwrap();
        let warning = out.warning.expect("model change");
        assert!(warning.contains("it only runs on English"), "{warning}");
        assert!(
            warning.contains("voxtype config set text.language en"),
            "{warning}"
        );
        let out = set_key(path.clone(), "hotkey.mode", "toggle").unwrap();
        assert_eq!(out.warning, None);

        // Unsetting goes through the same check.
        let out = unset_key(path.clone(), "hotkey.mode").unwrap();
        assert_eq!(out.warning, None);
        let out = unset_key(path.clone(), "text.lard_model_path").unwrap();
        assert!(out.warning.expect("still not English").contains("English"));

        // Declaring the language is the fix the warning named.
        set_key(
            path.clone(),
            "text.lard_model_path",
            model.to_str().unwrap(),
        )
        .unwrap();
        let out = set_key(path.clone(), "text.language", "EN").unwrap();
        assert_eq!(out.warning, None);
        assert_eq!(out.value, TypedValue::Str("en".into()));
        assert_eq!(reload(&path).text_language(), Some("en"));
        assert_eq!(crate::setup::lard::problem(&reload(&path)), None);

        // Taking it back stops the stage again, and says so.
        let out = unset_key(path.clone(), "text.language").unwrap();
        assert!(out
            .warning
            .expect("undeclared again")
            .contains("voxtype config set text.language en"));
    }

    #[test]
    fn text_language_takes_codes_and_reports_a_declaration_that_is_not_used() {
        let (_dir, path) = full_config();
        set_engine(path.clone(), "whisper").unwrap();
        set_key(path.clone(), "whisper.model", "large-v3-turbo").unwrap();

        for bad in ["english", "e", "en us", ""] {
            let err = set_key(path.clone(), "text.language", bad).unwrap_err();
            assert!(matches!(err, ConfigSetError::BadValue(_)), "{bad:?}: {err}");
        }
        assert_eq!(reload(&path).text.language, "auto");

        // The engine was told French: the declaration is written, changes
        // nothing, and the output says which setting wins.
        set_key(path.clone(), "whisper.language", "fr").unwrap();
        let out = set_key(path.clone(), "text.language", "en").unwrap();
        assert_eq!(
            out.warning.as_deref(),
            Some(
                "text.language is en, but text cleanup treats dictation as fr: \
                 whisper.language is fr, and the engine's language wins"
            )
        );
        assert_eq!(reload(&path).text_language(), Some("fr"));

        // Agreeing with the engine, or filling in for automatic detection,
        // is nothing to warn about.
        let out = set_key(path.clone(), "text.language", "fr-CA").unwrap();
        assert_eq!(out.warning, None);
        set_key(path.clone(), "whisper.language", "auto").unwrap();
        let out = set_key(path.clone(), "text.language", "pt-BR").unwrap();
        assert_eq!(out.warning, None);
        assert_eq!(reload(&path).text_language(), Some("pt-BR"));

        let out = set_key(path.clone(), "text.language", "auto").unwrap();
        assert_eq!(out.warning, None);
        assert_eq!(reload(&path).text_language(), None);
    }

    #[test]
    fn unset_key_restores_the_default() {
        let (_dir, path) = full_config();
        set_key(path.clone(), "hotkey.mode", "toggle").unwrap();
        assert_eq!(
            reload(&path).hotkey.mode,
            crate::config::ActivationMode::Toggle
        );

        unset_key(path.clone(), "hotkey.mode").unwrap();
        assert_eq!(
            reload(&path).hotkey.mode,
            crate::config::ActivationMode::PushToTalk,
            "unset should fall back to the built-in default"
        );
    }

    #[test]
    fn unset_key_is_idempotent() {
        let (_dir, path) = full_config();
        unset_key(path.clone(), "whisper.initial_prompt").unwrap();
        unset_key(path.clone(), "whisper.initial_prompt").unwrap();
        assert!(reload(&path).whisper.initial_prompt.is_none());
    }

    #[test]
    fn unsetting_an_absent_key_reports_it_and_leaves_the_file_alone() {
        let source = "[text]\nreplacements = { \"vox type\" = \"Voxtype\" }\n";
        let (dir, path) = temp_config(source);
        for key in ["text.replacements.nope", "osd.opacity"] {
            let out = unset_key(path.clone(), key).unwrap();
            assert!(!out.changed, "{key}");
            assert!(!out.restart_required, "{key}");
            assert_eq!(out.key, key);
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), source);
        assert!(
            !dir.path().join("config.toml.bak").exists(),
            "a no-op unset must not write anything"
        );

        let out = unset_key(path.clone(), "text.replacements.vox type").unwrap();
        assert!(out.changed);
        assert!(replacements(&path).is_empty());
    }

    #[test]
    fn quoted_key_segments_address_the_existing_entry() {
        // Quoting used to become part of the name: set created a second
        // entry '"cone ogres"' and unset reported success but removed nothing.
        let (_dir, path) = temp_config(INLINE_REPLACEMENTS);
        let out = set_key(path.clone(), "text.replacements.\"cone ogres\"", "Owners").unwrap();
        assert_eq!(out.key, "text.replacements.cone ogres");
        set_key(path.clone(), "text.replacements.'vox type'", "VoxType").unwrap();
        assert_eq!(
            replacements(&path),
            pairs(&[("cone ogres", "Owners"), ("vox type", "VoxType")])
        );
        assert!(!fs::read_to_string(&path).unwrap().contains("'\"cone"));

        let out = unset_key(path.clone(), "text.replacements.\"cone ogres\"").unwrap();
        assert!(out.changed);
        assert_eq!(replacements(&path), pairs(&[("vox type", "VoxType")]));

        set_key(path.clone(), "text.replacements.\"e.g.\"", "for example").unwrap();
        assert_eq!(
            replacements(&path),
            pairs(&[("vox type", "VoxType"), ("e.g.", "for example")])
        );
        let out = unset_key(path.clone(), "text.replacements.'e.g.'").unwrap();
        assert!(out.changed);
        assert_eq!(out.key, "text.replacements.\"e.g.\"");

        let before = fs::read_to_string(&path).unwrap();
        assert!(matches!(
            set_key(path.clone(), "text.replacements.\"cone ogres", "X"),
            Err(ConfigSetError::UnknownKey(_))
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn unset_key_rejects_unknown_keys() {
        let (_dir, path) = full_config();
        let err = unset_key(path, "nope.nope").unwrap_err();
        assert!(matches!(err, ConfigSetError::UnknownKey(_)));
    }

    #[test]
    fn replacements_map_entries_set_and_unset() {
        let (_dir, path) = full_config();
        set_key(path.clone(), "text.replacements.btw", "by the way").unwrap();
        set_key(path.clone(), "text.replacements.omw", "on my way").unwrap();

        let cfg = reload(&path);
        assert_eq!(
            cfg.text.replacements.get("btw").map(String::as_str),
            Some("by the way")
        );
        assert_eq!(
            cfg.text.replacements.get("omw").map(String::as_str),
            Some("on my way")
        );

        unset_key(path.clone(), "text.replacements.btw").unwrap();
        let cfg = reload(&path);
        assert!(!cfg.text.replacements.contains_key("btw"));
        assert!(
            cfg.text.replacements.contains_key("omw"),
            "unsetting one entry must not disturb the others"
        );
    }

    /// The inline form our own default config, README and CONFIGURATION.md
    /// show. Adding one entry used to replace the whole inline table with a
    /// fresh `[text.replacements]`, dropping every existing entry.
    const INLINE_REPLACEMENTS: &str = "# keep this comment\n[text]\nspoken_punctuation = true # keep me too\nreplacements = { \"cone ogres\" = \"CODEOWNERS\", \"vox type\" = \"Voxtype\" }\n";

    fn replacements(path: &std::path::Path) -> Vec<(String, String)> {
        let mut out: Vec<_> = reload(path).text.replacements.into_iter().collect();
        out.sort();
        out
    }

    fn pairs(entries: &[(&str, &str)]) -> Vec<(String, String)> {
        let mut out: Vec<_> = entries
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        out.sort();
        out
    }

    #[test]
    fn adding_to_inline_replacements_keeps_every_entry_inline() {
        let (_dir, path) = temp_config(INLINE_REPLACEMENTS);
        set_key(path.clone(), "text.replacements.inovara", "Enovara").unwrap();

        assert_eq!(
            replacements(&path),
            pairs(&[
                ("cone ogres", "CODEOWNERS"),
                ("vox type", "Voxtype"),
                ("inovara", "Enovara"),
            ])
        );
        let after = fs::read_to_string(&path).unwrap();
        assert!(
            after.contains(
                "replacements = { \"cone ogres\" = \"CODEOWNERS\", \"vox type\" = \"Voxtype\", inovara = \"Enovara\" }"
            ),
            "the table stays inline and tidy:\n{after}"
        );
        assert!(!after.contains("[text.replacements]"));
        assert!(after.contains("# keep this comment"));
        assert!(after.contains("spoken_punctuation = true # keep me too"));
    }

    #[test]
    fn overwriting_an_inline_replacement_keeps_the_others() {
        let (_dir, path) = temp_config(INLINE_REPLACEMENTS);
        set_key(path.clone(), "text.replacements.vox type", "VoxType").unwrap();
        assert_eq!(
            replacements(&path),
            pairs(&[("cone ogres", "CODEOWNERS"), ("vox type", "VoxType")])
        );
        let after = fs::read_to_string(&path).unwrap();
        assert!(after.contains(
            "replacements = { \"cone ogres\" = \"CODEOWNERS\", \"vox type\" = \"VoxType\" }"
        ));
    }

    #[test]
    fn unsetting_an_inline_replacement_removes_only_that_entry() {
        // Unset used to report success and leave an inline entry in place.
        let (_dir, path) = temp_config(INLINE_REPLACEMENTS);
        unset_key(path.clone(), "text.replacements.vox type").unwrap();
        assert_eq!(replacements(&path), pairs(&[("cone ogres", "CODEOWNERS")]));
        let after = fs::read_to_string(&path).unwrap();
        assert!(after.contains("replacements = { \"cone ogres\" = \"CODEOWNERS\" }"));

        unset_key(path.clone(), "text.replacements.cone ogres").unwrap();
        assert!(replacements(&path).is_empty());
        unset_key(path.clone(), "text.replacements.cone ogres").unwrap();
    }

    #[test]
    fn quoted_keys_with_spaces_round_trip_in_every_form() {
        for source in [
            INLINE_REPLACEMENTS,
            "[text.replacements]\n\"cone ogres\" = \"CODEOWNERS\"\n\"vox type\" = \"Voxtype\"\n",
        ] {
            let (_dir, path) = temp_config(source);
            set_key(path.clone(), "text.replacements.oh marky", "Omarchy").unwrap();
            assert_eq!(
                replacements(&path),
                pairs(&[
                    ("cone ogres", "CODEOWNERS"),
                    ("vox type", "Voxtype"),
                    ("oh marky", "Omarchy"),
                ]),
                "source:\n{source}"
            );
            let after = fs::read_to_string(&path).unwrap();
            assert!(after.contains("\"oh marky\" = \"Omarchy\""), "{after}");
        }
    }

    #[test]
    fn standard_replacements_table_is_unchanged_in_form() {
        let source = "[text.replacements]\n# my fixes\n\"vox type\" = \"Voxtype\" # spelling\n";
        let (_dir, path) = temp_config(source);
        set_key(path.clone(), "text.replacements.btw", "by the way").unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[text.replacements]\n# my fixes\n\"vox type\" = \"Voxtype\" # spelling\nbtw = \"by the way\"\n"
        );
        unset_key(path.clone(), "text.replacements.btw").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), source);
    }

    #[test]
    fn dotted_key_replacements_keep_every_entry() {
        for (source, expect) in [
            (
                "text.replacements = { \"vox type\" = \"Voxtype\" } # mine\n[hotkey]\nkey = \"HOME\"\n",
                "text.replacements = { \"vox type\" = \"Voxtype\", btw = \"by the way\" } # mine\n",
            ),
            (
                "[text]\nreplacements.\"vox type\" = \"Voxtype\"\n",
                "replacements.btw = \"by the way\"",
            ),
            (
                "text.replacements.\"vox type\" = \"Voxtype\"\n",
                "text.replacements.btw = \"by the way\"",
            ),
        ] {
            let (_dir, path) = temp_config(source);
            set_key(path.clone(), "text.replacements.btw", "by the way").unwrap();
            assert_eq!(
                replacements(&path),
                pairs(&[("vox type", "Voxtype"), ("btw", "by the way")]),
                "source:\n{source}"
            );
            let after = fs::read_to_string(&path).unwrap();
            assert!(after.contains(expect), "source:\n{source}\nafter:\n{after}");

            unset_key(path.clone(), "text.replacements.vox type").unwrap();
            assert_eq!(
                replacements(&path),
                pairs(&[("btw", "by the way")]),
                "source:\n{source}"
            );
        }
    }

    #[test]
    fn keys_in_an_inline_section_keep_their_siblings() {
        // Not only replacements: any section written inline used to lose
        // every other setting in it when one key was set.
        let source = "text = { spoken_punctuation = true, replacements = { \"vox type\" = \"Voxtype\" } }\nosd = { position = \"top-right\" }\n";
        let (_dir, path) = temp_config(source);
        set_key(path.clone(), "text.format_numbers", "true").unwrap();
        set_key(path.clone(), "text.replacements.btw", "by the way").unwrap();
        set_key(path.clone(), "osd.opacity", "0.5").unwrap();

        let cfg = reload(&path);
        assert!(cfg.text.spoken_punctuation);
        assert!(cfg.text.format_numbers);
        assert_eq!(cfg.osd.position, crate::osd::config::OsdPosition::TopRight);
        assert_eq!(cfg.osd.opacity, 0.5);
        assert_eq!(
            replacements(&path),
            pairs(&[("vox type", "Voxtype"), ("btw", "by the way")])
        );

        unset_key(path.clone(), "osd.position").unwrap();
        let cfg = reload(&path);
        assert_eq!(
            cfg.osd.position,
            crate::config::Config::default().osd.position
        );
        assert_eq!(cfg.osd.opacity, 0.5);
    }

    #[test]
    fn no_replacement_is_lost_across_a_round_trip() {
        // Add, overwrite and remove entries in every form a user can write
        // the table in, and check the final map against a model of it.
        for source in [
            INLINE_REPLACEMENTS,
            "[text.replacements]\n\"cone ogres\" = \"CODEOWNERS\"\n\"vox type\" = \"Voxtype\"\n",
            "text.replacements = { \"cone ogres\" = \"CODEOWNERS\", \"vox type\" = \"Voxtype\" }\n",
            "text = { replacements = { \"cone ogres\" = \"CODEOWNERS\", \"vox type\" = \"Voxtype\" } }\n",
            "[text]\nreplacements.\"cone ogres\" = \"CODEOWNERS\"\nreplacements.\"vox type\" = \"Voxtype\"\n",
        ] {
            let (_dir, path) = temp_config(source);
            let mut model: std::collections::BTreeMap<String, String> = [
                ("cone ogres", "CODEOWNERS"),
                ("vox type", "Voxtype"),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();

            let steps: &[(&str, Option<&str>)] = &[
                ("inovara", Some("Enovara")),
                ("oh marky", Some("Omarchy")),
                ("vox type", Some("VoxType")),
                ("cone ogres", None),
                ("btw", Some("by the way")),
                ("inovara", None),
                ("cone ogres", Some("CODEOWNERS")),
            ];
            for (key, value) in steps {
                let dotted = format!("text.replacements.{key}");
                match value {
                    Some(v) => {
                        set_key(path.clone(), &dotted, v).unwrap();
                        model.insert(key.to_string(), v.to_string());
                    }
                    None => {
                        unset_key(path.clone(), &dotted).unwrap();
                        model.remove(*key);
                    }
                }
                let got: std::collections::BTreeMap<_, _> =
                    reload(&path).text.replacements.into_iter().collect();
                assert_eq!(got, model, "source:\n{source}\nafter step {key:?}");
            }
        }
    }

    #[test]
    fn set_key_preserves_comments() {
        let mut base = crate::config::default_config_content();
        let marker = "\n# VOXTYPE-TEST-MARKER: keep this comment\n";
        let at = base.find('\n').map(|i| i + 1).unwrap_or(0);
        base.insert_str(at, marker);
        let (_dir, path) = temp_config(&base);

        set_key(path.clone(), "osd.position", "top-right").unwrap();
        let after = fs::read_to_string(&path).unwrap();
        assert!(after.contains("# VOXTYPE-TEST-MARKER: keep this comment"));
        assert!(after.contains("position = \"top-right\""));
    }

    #[test]
    fn set_key_creates_missing_tables() {
        // A user config with only [hotkey] must still accept a key in a
        // table that isn't there yet.
        let (_dir, path) = temp_config("[hotkey]\nkey = \"HOME\"\n");
        set_key(path.clone(), "osd.opacity", "0.5").unwrap();
        let cfg = reload(&path);
        assert_eq!(cfg.osd.opacity, 0.5);
        assert_eq!(cfg.hotkey.key, "HOME", "existing settings must survive");
    }

    /// The macOS menu bar (src/menubar.rs) routes its three settings through
    /// this module. That file is behind `#[cfg(target_os = "macos")]`, so
    /// nothing on a Linux CI runner compiles it and no test there can call
    /// those functions. These cases stand in for it: they assert the exact
    /// key/value pairs the menu sends are accepted, so a schema change that
    /// would silently turn a menu item into a no-op fails here instead of on
    /// a user's Mac.
    ///
    /// Before #576 the menu bar edited config.toml with regular expressions
    /// and corrupted it. The fix was to delegate here; this is the part of
    /// that fix a Linux runner can actually verify.
    #[test]
    fn menubar_settings_are_accepted() {
        let original = r#"engine = "whisper"

[hotkey]
key = "SCROLLLOCK"
mode = "push_to_talk"

# How transcribed text reaches the focused window.
[output]
mode = "type"
type_delay_ms = 5
"#;

        for (key, value) in [
            ("output.mode", "type"),
            ("output.mode", "clipboard"),
            ("output.mode", "paste"),
            ("output.mode", "file"),
            ("hotkey.mode", "push_to_talk"),
            ("hotkey.mode", "toggle"),
        ] {
            let (_dir, path) = temp_config(original);
            set_key(path.clone(), key, value)
                .unwrap_or_else(|e| panic!("the menu bar sets {key} = {value}, rejected: {e}"));

            let text = fs::read_to_string(&path).unwrap();
            assert!(
                text.contains("[output]") && text.contains("[hotkey]"),
                "setting {key} destroyed a section header:\n{text}"
            );
            assert!(
                text.contains("# How transcribed text reaches the focused window."),
                "setting {key} dropped comments:\n{text}"
            );

            let cfg = crate::config::load_config(Some(&path))
                .unwrap_or_else(|e| panic!("config unloadable after setting {key}: {e}"));
            assert_eq!(
                cfg.output.type_delay_ms, 5,
                "setting {key} disturbed an unrelated key"
            );
        }
    }

    /// The menu bar's engine picker uses the dedicated `set_engine` entry
    /// point, and passes `TranscriptionEngine::name()` straight through.
    #[test]
    fn menubar_engine_names_are_accepted() {
        for name in ENGINE_NAMES {
            let (_dir, path) = temp_config("[hotkey]\nkey = \"HOME\"\n");

            // An engine whose Cargo feature is absent is refused on purpose:
            // writing it would leave a config the daemon cannot start with.
            if !engine_feature_compiled(name) {
                assert!(
                    set_engine(path.clone(), name).is_err(),
                    "{name} is not compiled in and must be refused, not written"
                );
                continue;
            }

            let original = fs::read(&path).unwrap();
            if let Err(error) = set_engine(path.clone(), name) {
                assert!(
                    matches!(error, ConfigSetError::IncompatibleModel(_))
                        && matches!(*name, "parakeet" | "cohere" | "gguf"),
                    "{error}"
                );
                assert_eq!(fs::read(&path).unwrap(), original);
                continue;
            }

            let text = fs::read_to_string(&path).unwrap();
            assert!(
                !text.contains("[\"\"]"),
                "engine must be a root key, not a table named \"\":\n{text}"
            );

            let cfg = crate::config::load_config(Some(&path)).unwrap();
            assert_eq!(cfg.engine.name(), *name);
        }
    }

    #[test]
    fn compiled_engines_matches_feature_flags_and_excludes_uncompiled() {
        let engines = compiled_engines();
        assert!(engines.contains(&TranscriptionEngine::Whisper));
        for engine in &engines {
            assert!(
                engine.info().compiled,
                "compiled_engines() returned uncompiled engine {:?}",
                engine
            );
        }
        assert_eq!(
            engines.contains(&TranscriptionEngine::Cohere),
            engine_feature_compiled("cohere"),
            "Cohere presence in compiled_engines() must match feature flag"
        );
    }

    #[test]
    fn active_engine_model_returns_cohere_model_not_whisper() {
        let mut config = crate::config::Config {
            engine: TranscriptionEngine::Cohere,
            cohere: Some(crate::config::CohereConfig {
                model: "cohere-transcribe-q4f16".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        };
        config.whisper.model = "large-v3-turbo".to_string();
        assert_eq!(active_engine_model(&config), "cohere-transcribe-q4f16");

        config.cohere = None;
        assert_eq!(
            active_engine_model(&config),
            crate::config::CohereConfig::default().model
        );
    }

    /// The format-update transaction generalized `select-model` to parakeet
    /// and cohere. Every refusal must leave the file byte-identical.
    #[test]
    fn select_model_refusals_preserve_config_bytes() {
        let original = "# mine\nengine = \"parakeet\"\n\n[parakeet]\nmodel = \"parakeet-tdt-0.6b-v3\" # keep\n";
        let (_dir, path) = temp_config(original);
        let models = tempfile::tempdir().unwrap();
        for (engine, model, language) in [
            ("whisper", "base.en", None),
            ("whisper", "base.en", Some("en")),
            ("moonshine", "base", None),
            ("soniox", "stt-rt-preview", None),
            ("nonesuch", "base", None),
            ("parakeet", "parakeet-ultra-Q8_0.gguf", Some("en")),
            // Not installed under any models directory a test can see.
            ("parakeet", "/nonexistent/parakeet-ultra-Q8_0.gguf", None),
            (
                "cohere",
                "/nonexistent/cohere-transcribe-03-2026-Q4_K_M.gguf",
                None,
            ),
        ] {
            let error =
                select_model_in(path.clone(), engine, model, language, models.path(), false)
                    .unwrap_err();
            assert_eq!(error.exit_code(), 2, "{engine} {model}: {error}");
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                original,
                "{engine} {model}"
            );
        }
    }

    /// Cloud engines have nothing to download, so select-model refuses them
    /// with the `config set engine` command, not a download that cannot work.
    #[test]
    fn select_model_points_cloud_engines_at_set_engine() {
        let original = "engine = \"parakeet\"\n";
        let (_dir, path) = temp_config(original);
        let models = tempfile::tempdir().unwrap();
        for (engine, model) in [("soniox", "stt-rt-v6"), ("deepgram", "nova-3")] {
            let error = select_model_in(path.clone(), engine, model, None, models.path(), false)
                .unwrap_err();
            let message = error.to_string();
            assert!(message.contains("has none"), "{engine}: {message}");
            assert!(
                message.contains(&format!("voxtype config set engine {engine}")),
                "{engine}: {message}"
            );
            assert_eq!(fs::read_to_string(&path).unwrap(), original, "{engine}");
        }
    }

    /// Engines outside the GGUF format-update path, each with its default
    /// catalog model: what the Settings panel's Use offers for them.
    const OTHER_ENGINES: &[&str] = &[
        "whisper",
        "moonshine",
        "sensevoice",
        "paraformer",
        "dolphin",
        "omnilingual",
        "openvino",
    ];

    /// Lay down the files the cheap installed-model check looks for.
    fn install_model(models: &std::path::Path, engine: &str, model: &str) {
        if engine == "whisper" {
            fs::write(
                models.join(format!("ggml-{model}.bin")),
                [b"lmgg".as_slice(), &[0u8; 44]].concat(),
            )
            .unwrap();
            return;
        }
        let dir_name = crate::model_catalog::model_dir_name(engine, model);
        let dir = models.join(&dir_name);
        fs::create_dir_all(&dir).unwrap();
        let files: Vec<String> = if engine == "openvino" {
            [
                "openvino_encoder_model.xml",
                "openvino_encoder_model.bin",
                "openvino_decoder_model.xml",
                "openvino_decoder_model.bin",
                "tokenizer.json",
                "preprocessor_config.json",
            ]
            .map(String::from)
            .to_vec()
        } else {
            crate::setup::model::expected_file_names(engine, &dir_name)
        };
        assert!(!files.is_empty(), "{engine} {model} has no expected files");
        for name in files {
            let file = dir.join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, b"x").unwrap();
        }
    }

    const PARAKEET_CONFIG: &str =
        "# mine\nengine = \"parakeet\" # keep\n\n[parakeet]\nmodel = \"parakeet-tdt-0.6b-v3\"\n";

    /// Use on an installed model of any compiled engine switches to it in one
    /// write: engine and model together, comments kept.
    #[test]
    fn select_model_switches_to_every_compiled_engine() {
        for &engine in OTHER_ENGINES
            .iter()
            .filter(|engine| engine_feature_compiled(engine))
        {
            let model = crate::model_catalog::default_model(engine);
            let (_dir, path) = temp_config(PARAKEET_CONFIG);
            let models = tempfile::tempdir().unwrap();
            install_model(models.path(), engine, model);

            select_model_in(path.clone(), engine, model, None, models.path(), false)
                .unwrap_or_else(|e| panic!("{engine} {model}: {e}"));

            let config = reload(&path);
            assert_eq!(config.engine.name(), engine);
            assert_eq!(config.model_name(), model, "{engine}");
            let text = fs::read_to_string(&path).unwrap();
            assert!(text.contains("# mine"), "{engine}: {text}");
            assert!(text.contains("parakeet-tdt-0.6b-v3"), "{engine}: {text}");
        }
    }

    /// A compiled engine whose model is not on disk is refused before
    /// anything is written, with the download command to fix it.
    #[test]
    fn select_model_refuses_a_missing_model_of_a_compiled_engine() {
        for &engine in OTHER_ENGINES
            .iter()
            .filter(|engine| engine_feature_compiled(engine))
        {
            let model = crate::model_catalog::default_model(engine);
            let (_dir, path) = temp_config(PARAKEET_CONFIG);
            let models = tempfile::tempdir().unwrap();

            let error = select_model_in(path.clone(), engine, model, None, models.path(), false)
                .expect_err(engine);
            assert!(
                matches!(error, ConfigSetError::IncompatibleModel(_)),
                "{engine}: {error}"
            );
            assert_eq!(error.exit_code(), 2);
            assert!(error.to_string().contains("missing"), "{engine}: {error}");
            assert!(
                error.to_string().contains("voxtype setup --download"),
                "{engine}: {error}"
            );
            assert_eq!(fs::read_to_string(&path).unwrap(), PARAKEET_CONFIG);
        }
    }

    /// Retired 1.x ONNX and uncompiled engines are refused before touching config.
    #[test]
    fn select_model_refuses_an_engine_not_compiled_in() {
        for &engine in OTHER_ENGINES
            .iter()
            .filter(|engine| !engine_feature_compiled(engine))
        {
            let catalog_default = crate::model_catalog::default_model(engine);
            let model = if catalog_default.is_empty() {
                "legacy-model"
            } else {
                catalog_default
            };
            let (_dir, path) = temp_config(PARAKEET_CONFIG);
            let models = tempfile::tempdir().unwrap();
            if !catalog_default.is_empty() {
                install_model(models.path(), engine, model);
            }

            let error = select_model_in(path.clone(), engine, model, None, models.path(), false)
                .expect_err(engine);
            assert_eq!(error.exit_code(), 2);
            let message = error.to_string();
            if crate::model_catalog::is_retired_onnx_engine(engine) {
                assert!(
                    matches!(error, ConfigSetError::IncompatibleModel(_)),
                    "{engine}: {error}"
                );
                assert!(
                    message.contains("removed in voxtype 2.0"),
                    "{engine}: {message}"
                );
            } else {
                assert!(
                    matches!(error, ConfigSetError::IncompatibleModel(_))
                        || matches!(error, ConfigSetError::EngineNotCompiled { .. }),
                    "{engine}: {error}"
                );
            }
            assert_eq!(fs::read_to_string(&path).unwrap(), PARAKEET_CONFIG);
        }
    }

    #[test]
    fn select_model_ctranslate2_validates_directory_atomically() {
        let original = "engine = \"whisper\"\n[whisper]\nmode = \"ctranslate2\"\nmodel = \"old\"\n";
        let (_dir, path) = temp_config(original);
        let models = tempfile::tempdir().unwrap();
        let model = models.path().join("ct2");
        fs::create_dir(&model).unwrap();
        for file in [
            "model.bin",
            "config.json",
            "tokenizer.json",
            "vocabulary.txt",
        ] {
            fs::write(model.join(file), b"fixture").unwrap();
        }
        let name = model.to_str().unwrap();
        if cfg!(feature = "ctranslate2") {
            select_model_in(path.clone(), "whisper", name, None, models.path()).unwrap();
            let selected = reload(&path);
            assert_eq!(selected.whisper.model, name);
            assert_eq!(
                selected.whisper.effective_mode(),
                crate::config::WhisperMode::Ctranslate2
            );
            let before = fs::read_to_string(&path).unwrap();
            fs::remove_file(model.join("tokenizer.json")).unwrap();
            let error =
                select_model_in(path.clone(), "whisper", name, None, models.path()).unwrap_err();
            assert!(error.to_string().contains("tokenizer.json"), "{error}");
            assert_eq!(fs::read_to_string(&path).unwrap(), before);
        } else {
            let error =
                select_model_in(path.clone(), "whisper", name, None, models.path()).unwrap_err();
            assert!(
                error.to_string().contains("--features ctranslate2"),
                "{error}"
            );
            assert_eq!(fs::read_to_string(&path).unwrap(), original);
        }
    }

    /// A custom Whisper checkpoint is a path, as the transcriber resolves it.
    #[test]
    fn select_model_accepts_a_custom_whisper_file() {
        let (_dir, path) = temp_config(PARAKEET_CONFIG);
        let models = tempfile::tempdir().unwrap();
        let custom = models.path().join("my-finetune.bin");
        let custom = custom.to_str().unwrap();

        let error = select_model_in(path.clone(), "whisper", custom, None, models.path(), false)
            .expect_err("missing file");
        assert!(error.to_string().contains("missing"), "{error}");
        assert_eq!(fs::read_to_string(&path).unwrap(), PARAKEET_CONFIG);

        fs::write(custom, [b"lmgg".as_slice(), &[0u8; 44]].concat()).unwrap();
        select_model_in(path.clone(), "whisper", custom, None, models.path(), false).unwrap();
        let config = reload(&path);
        assert_eq!(config.engine.name(), "whisper");
        assert_eq!(config.whisper.model, custom);
    }

    #[test]
    fn merge_replacements_overwrites_existing_and_preserves_comments() {
        let mut base = crate::config::default_config_content();
        base.push_str(
            "\n# keep this replacements comment\n[text.replacements]\n\"omaar gielen\" = \"old value\"\n\"btw\" = \"by the way\"\n",
        );
        let (_dir, path) = temp_config(&base);
        merge_replacements(
            path.clone(),
            &[
                ("omaar gielen".to_string(), "Omarchy menu".to_string()),
                ("oh marky".to_string(), "Omarchy".to_string()),
            ],
        )
        .unwrap();

        let cfg = reload(&path);
        assert_eq!(
            cfg.text
                .replacements
                .get("omaar gielen")
                .map(String::as_str),
            Some("Omarchy menu"),
            "existing key must be overwritten"
        );
        assert_eq!(
            cfg.text.replacements.get("oh marky").map(String::as_str),
            Some("Omarchy")
        );
        assert_eq!(
            cfg.text.replacements.get("btw").map(String::as_str),
            Some("by the way"),
            "unrelated entries must survive"
        );
        let after = fs::read_to_string(&path).unwrap();
        assert!(
            after.contains("# keep this replacements comment"),
            "comment lost: {after}"
        );
    }

    #[test]
    fn hotkey_additional_keys_set_and_unset_normalize_key_array_shorthand() {
        let (_dir, path) = temp_config("[hotkey]\nkey = [\"INSERT\", \"RIGHTALT\"]\n");
        let initial = reload(&path);
        assert_eq!(initial.hotkey.key, "INSERT");
        assert_eq!(initial.hotkey.additional_keys, vec!["RIGHTALT"]);

        set_key(path.clone(), "hotkey.additional_keys", "F13, F14").unwrap();
        let updated = reload(&path);
        assert_eq!(updated.hotkey.key, "INSERT");
        assert_eq!(updated.hotkey.additional_keys, vec!["F13", "F14"]);

        // Unsetting clears additional_keys
        let unset = unset_key(path.clone(), "hotkey.additional_keys").unwrap();
        assert!(unset.changed);
        let cleared = reload(&path);
        assert_eq!(cleared.hotkey.key, "INSERT");
        assert!(cleared.hotkey.additional_keys.is_empty());

        // Unsetting on a config that only used `key = [...]` also collapses it
        let (_dir2, path2) = temp_config("[hotkey]\nkey = [\"INSERT\", \"RIGHTALT\"]\n");
        let unset2 = unset_key(path2.clone(), "hotkey.additional_keys").unwrap();
        assert!(unset2.changed);
        let collapsed = reload(&path2);
        assert_eq!(collapsed.hotkey.key, "INSERT");
        assert!(collapsed.hotkey.additional_keys.is_empty());
    }

    #[test]
    fn tinyasr_engine_keys_and_select_model_round_trip() {
        let (_dir, path) = temp_config("[hotkey]\nkey = \"HOME\"\n");
        set_engine(path.clone(), "tinyasr").unwrap();
        let cfg = reload(&path);
        assert_eq!(cfg.engine, TranscriptionEngine::TinyAsr);
        assert_eq!(cfg.model_name(), "en-ru-uk.tzf");

        set_key(path.clone(), "tinyasr.language", "sr-Latn,hr").unwrap();
        set_key(path.clone(), "tinyasr.beam_size", "2").unwrap();
        set_key(path.clone(), "tinyasr.streaming", "true").unwrap();
        set_key(path.clone(), "tinyasr.initial_prompt", "Voxtype, PipeWire").unwrap();
        assert!(set_key(path.clone(), "tinyasr.beam_size", "0").is_err());

        let updated = reload(&path);
        let ta = updated.tinyasr.as_ref().unwrap();
        assert_eq!(
            ta.language,
            crate::config::LanguageConfig::Multiple(vec!["sr-Latn".into(), "hr".into()])
        );
        assert_eq!(ta.beam_size, 2);
        assert!(ta.streaming);
        assert_eq!(ta.initial_prompt.as_deref(), Some("Voxtype, PipeWire"));

        // select_model_in validates on-disk `.tzf` magic & size.
        let models = tempfile::tempdir().unwrap();
        assert!(select_model_in(
            path.clone(),
            "tinyasr",
            "fr-de.tzf",
            None,
            models.path(),
            false
        )
        .is_err());

        let pack = crate::setup::model::find_tinyasr_model("fr-de.tzf").unwrap();
        let f = fs::File::create(models.path().join(pack.name)).unwrap();
        (&f).write_all(b"TZF7").unwrap();
        f.set_len(pack.size).unwrap();
        select_model_in(
            path.clone(),
            "tinyasr",
            "fr-de.tzf",
            None,
            models.path(),
            false,
        )
        .unwrap();
        assert_eq!(reload(&path).model_name(), "fr-de.tzf");
    }
}
