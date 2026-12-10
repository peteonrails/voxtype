//! Model-format capabilities shared by selection, pickers and runtime dispatch.
//! Loading a config never migrates it. Only an intentional engine selection may
//! substitute an installed compatible checkpoint for an unsupported retained one.
use crate::config::{Config, TranscriptionEngine};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug)]
pub struct BackendCapabilities {
    pub parakeet_onnx: bool,
    pub parakeet_gguf: bool,
    pub cohere_onnx: bool,
    pub cohere_gguf: bool,
    pub gguf: bool,
}

impl BackendCapabilities {
    pub const fn compiled() -> Self {
        Self {
            parakeet_onnx: cfg!(feature = "parakeet"),
            parakeet_gguf: cfg!(feature = "parakeet-gguf"),
            cohere_onnx: cfg!(feature = "cohere"),
            cohere_gguf: cfg!(feature = "cohere-gguf"),
            gguf: cfg!(feature = "gguf"),
        }
    }

    pub fn supports(self, engine: &str, model: &str) -> bool {
        match (engine, is_gguf(model)) {
            ("parakeet", true) => self.parakeet_gguf,
            ("parakeet", false) => self.parakeet_onnx,
            ("cohere", true) => self.cohere_gguf,
            ("cohere", false) => self.cohere_onnx,
            ("gguf", true) => self.gguf,
            _ => crate::config_set::engine_feature_compiled(engine),
        }
    }
}

pub fn is_gguf(model: &str) -> bool {
    model.to_ascii_lowercase().ends_with(".gguf")
}

/// Validate explicitly provisioned CTranslate2 weights without loading native code.
pub fn ctranslate2_model_path(model: &str) -> Result<PathBuf, String> {
    ctranslate2_model_path_for("whisper.model", model)
}

/// Validate explicitly provisioned CTranslate2 weights for a named config field or flag.
pub fn ctranslate2_model_path_for(field: &str, model: &str) -> Result<PathBuf, String> {
    let path = Path::new(model);
    if !path.is_absolute() {
        return Err(format!("{field} must be an absolute path to a local CTranslate2 model directory (containing model.bin, config.json, and tokenizer.json), not a whisper.cpp .bin model"));
    }
    for file in ["model.bin", "config.json", "tokenizer.json"] {
        if !path.join(file).is_file() {
            return Err(format!("Missing {}. Download CTranslate2-format Whisper weights; whisper.cpp weights are incompatible", path.join(file).display()));
        }
    }
    if !["vocabulary.txt", "vocabulary.json"]
        .iter()
        .any(|file| path.join(file).is_file())
    {
        return Err(format!(
            "CTranslate2 vocabulary.txt or vocabulary.json is missing in {}",
            path.display()
        ));
    }
    Ok(path.to_path_buf())
}

/// Validate Whisper options supported by the native CTranslate2 CPU backend.
pub fn validate_ctranslate2_options(whisper: &crate::config::WhisperConfig) -> Result<(), String> {
    if whisper.streaming
        || whisper.gpu_isolation
        || whisper.gpu_device.is_some()
        || whisper.flash_attention
        || whisper.context_window_optimization
    {
        return Err("CTranslate2 currently supports CPU batch inference. Disable whisper.streaming, gpu_isolation, gpu_device, flash_attention, and context_window_optimization for this mode".into());
    }
    if whisper.threads == Some(0) {
        return Err("whisper.threads must be greater than zero when specified".into());
    }
    if let crate::config::LanguageConfig::Multiple(codes) = &whisper.language {
        if codes.is_empty() || codes.iter().any(|code| code == "auto") {
            return Err(
                "A constrained language set must contain language codes, not auto or an empty list"
                    .into(),
            );
        }
    }
    if let Some(other) = whisper.ctranslate2_compute_type.as_deref() {
        if !matches!(other, "auto" | "int8" | "float32") {
            return Err(format!(
                "Unsupported CPU compute type '{other}'; choose auto, int8, or float32"
            ));
        }
    }
    Ok(())
}

/// Validate that CTranslate2 is compiled in and configured with compatible options and weights.
pub fn validate_ctranslate2_config(whisper: &crate::config::WhisperConfig) -> Result<(), String> {
    if !cfg!(feature = "ctranslate2") {
        return Err("CTranslate2 is not compiled into this binary. Build with --features ctranslate2, or set whisper.mode = \"local\".".into());
    }
    validate_ctranslate2_options(whisper)?;
    ctranslate2_model_path(&whisper.model)?;
    Ok(())
}

/// Do not silently turn an explicit streaming request into batch inference.
pub fn validate_mode(engine: &str, model: &str, streaming: bool) -> Result<(), String> {
    if engine == "parakeet" && is_gguf(model) && streaming {
        return Err("Parakeet GGUF (including Ultra) is batch-only; streaming = true requires a supported legacy streaming checkpoint. Keep that selection, or explicitly disable parakeet.streaming before choosing GGUF. Config unchanged.".into());
    }
    if engine == "gguf" && streaming {
        return Err("Generic GGUF checkpoints run offline only; streaming = true is not implemented. Set gguf.streaming = false or keep the existing engine. Config unchanged.".into());
    }
    Ok(())
}

pub fn validate_gguf_choice(
    model: &str,
    architecture: &str,
    language: &str,
    streaming: bool,
) -> Result<(), String> {
    validate_mode("gguf", model, streaming)?;
    let Some(checkpoint) = Path::new(model)
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(crate::setup::model::find_pending_gguf_model)
    else {
        if architecture.trim().is_empty() {
            return Err(
                "A custom GGUF model requires an explicit gguf.architecture. Config unchanged."
                    .into(),
            );
        }
        return Ok(());
    };
    if checkpoint.arch != architecture {
        return Err(format!(
            "Model '{}' uses the '{}' architecture, not '{}'. Config unchanged.",
            checkpoint.name, checkpoint.arch, architecture
        ));
    }
    if !checkpoint.languages.contains(&language) {
        let scope = if checkpoint.name == "moonshine-base-ja-Q8_0.gguf" {
            "Japanese only".to_string()
        } else {
            format!("supports {}", checkpoint.languages.join(", "))
        };
        return Err(format!(
            "Model '{}' is {scope}; language '{language}' is unsupported. Config unchanged.",
            checkpoint.name
        ));
    }
    Ok(())
}

pub fn validate_backend(engine: &str, model: &str) -> Result<(), String> {
    if engine == "gguf" && !is_gguf(model) {
        return Err(format!(
            "gguf model '{model}' is not a .gguf checkpoint. Config unchanged."
        ));
    }
    if let Some(checkpoint) = Path::new(model)
        .file_name()
        .and_then(|p| p.to_str())
        .and_then(crate::setup::model::find_gguf_model)
    {
        if checkpoint.engine != engine {
            return Err(format!("Model '{model}' belongs to {}, not {engine}. Select an engine-compatible checkpoint; config unchanged.", checkpoint.engine));
        }
    }
    if BackendCapabilities::compiled().supports(engine, model) {
        return Ok(());
    }
    let format = if is_gguf(model) { "GGUF" } else { "ONNX" };
    let feature = if engine == "gguf" {
        "gguf".to_string()
    } else if is_gguf(model) {
        format!("{engine}-gguf")
    } else {
        engine.to_string()
    };
    let default = crate::model_catalog::default_model(engine);
    Err(format!(
        "{engine} model '{model}' selects the {format} backend, which is not compiled into this binary (requires --features {feature}). GGUF and ONNX require different backend features. Choose a compatible model with `voxtype config set {engine}.model {default}` (download first with `voxtype setup --download --model {default}`), or install a build supporting this explicit {format} model. Config unchanged."
    ))
}

pub fn model_path_in(models: &Path, model: &str) -> PathBuf {
    let path = Path::new(model);
    if path.exists() || path.is_absolute() {
        path.to_path_buf()
    } else {
        models.join(model)
    }
}

/// Validate a targeted choice before committing. No downloads or worker spawn.
pub fn validate_ready_in(engine: &str, model: &str, models: &Path) -> Result<(), String> {
    validate_backend(engine, model)?;
    if !matches!(engine, "parakeet" | "cohere" | "gguf") {
        return Ok(());
    }
    let path = model_path_in(models, model);
    let present = if is_gguf(model) {
        let name = Path::new(model)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(model);
        match crate::setup::model::find_gguf_model(name) {
            Some(checkpoint) => crate::setup::model::validate_gguf_model(&path, checkpoint).is_ok(),
            None => {
                let size = crate::setup::model::find_pending_gguf_model(name)
                    .map(|checkpoint| checkpoint.size);
                crate::setup::model::validate_download(
                    &path,
                    size,
                    crate::setup::model::ContentCheck::Gguf,
                )
                .is_ok()
            }
        }
    } else {
        crate::model_catalog::model_health_in(models, engine, model)
            == crate::model_catalog::ModelHealth::Present
    };
    if !present {
        return Err(format!("{engine} model '{model}' is missing or incomplete at {}. Config unchanged. Select an installed compatible model, or consent to download it: {}", path.display(), crate::model_catalog::download_command(engine, model)));
    }
    Ok(())
}

pub fn validate_ready(engine: &str, model: &str) -> Result<(), String> {
    validate_ready_in(engine, model, &Config::models_dir())?;
    validate_worker(engine, model)
}

/// A GGUF checkpoint runs in the companion worker, so selecting one without
/// the worker installed would leave the daemon unable to load it.
pub fn validate_worker(engine: &str, model: &str) -> Result<(), String> {
    #[cfg(any(feature = "parakeet-gguf", feature = "cohere-gguf", feature = "gguf"))]
    if matches!(engine, "parakeet" | "cohere" | "gguf") && is_gguf(model) {
        let worker = crate::transcribe::gguf_subprocess::worker_path();
        if which::which(&worker).is_err() {
            return Err(format!("Matching GGUF worker '{}' is missing or not executable. Install the worker packaged with this application, or set VOXTYPE_GGUF_WORKER to a compatible executable. Config unchanged.", worker.display()));
        }
    }
    #[cfg(not(any(feature = "parakeet-gguf", feature = "cohere-gguf", feature = "gguf")))]
    let _ = (engine, model);
    Ok(())
}

/// A GGUF model asking for a `gguf_backend` the worker of the running build
/// was not built with (`vulkan` on a CPU-only build) installs and validates
/// fine, then fails when the worker loads it. Catch that before.
pub fn validate_gguf_backend(config: &Config) -> Result<(), String> {
    match crate::setup::variant_check::gguf_backend_mismatch(config) {
        Some(mismatch) => Err(mismatch.explanation()),
        None => Ok(()),
    }
}

/// The installed-model check `validate_ready_in` leaves to the GGUF-capable
/// engines, for every other engine an explicit selection can name. Kept out
/// of `validate_ready_in` because restart validation runs that for whatever
/// engine is configured, and a Whisper config in remote mode has no local
/// model to find.
pub fn validate_installed_in(engine: &str, model: &str, models: &Path) -> Result<(), String> {
    let path = Path::new(model);
    let present = if engine == "whisper" && (path.is_absolute() || model.ends_with(".bin")) {
        // A custom Whisper checkpoint is a file path, as the transcriber
        // resolves it, not a catalog name under the models directory.
        let file = model_path_in(models, model);
        file.is_file()
            && crate::setup::model::validate_download(
                &file,
                None,
                crate::setup::model::ContentCheck::Ggml,
            )
            .is_ok()
    } else {
        crate::model_catalog::model_health_in(models, engine, model)
            == crate::model_catalog::ModelHealth::Present
    };
    if !present {
        return Err(format!("{engine} model '{model}' is missing or incomplete in {}. Config unchanged. Select an installed model, or download it first: {}", models.display(), crate::model_catalog::download_command(engine, model)));
    }
    Ok(())
}

/// Resolve only an intentional engine switch. Never rewrite on config load.
pub fn select_engine_model_in(
    engine: &str,
    retained: Option<&str>,
    models: &Path,
) -> Result<String, String> {
    if let Some(model) = retained {
        if BackendCapabilities::compiled().supports(engine, model) {
            validate_ready_in(engine, model, models)?;
            return Ok(model.into());
        }
    }
    let default = crate::model_catalog::default_model(engine);
    let choice = std::iter::once(default)
        .chain(crate::model_catalog::model_catalog(engine))
        .find(|model| validate_ready_in(engine, model, models).is_ok());
    match choice {
        Some(model) => Ok(model.into()),
        None => Err(format!(
            "No installed compatible {engine} model is available. {}",
            validate_ready_in(engine, retained.unwrap_or(default), models).unwrap_err()
        )),
    }
}

/// Read the final file snapshot before any frontend requests a service restart.
pub fn validate_saved_for_restart(path: &Path) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let config: Config = toml::from_str(&text).map_err(|error| error.to_string())?;
    validate_config_backend(&config)?;
    validate_ready(config.engine.name(), config.model_name())?;
    validate_idle_for_restart(&config)
}

/// Refuse a restart while an utterance or meeting is in progress.
pub fn validate_idle_for_restart(config: &Config) -> Result<(), String> {
    if !crate::daemon_status::is_daemon_running() {
        return Ok(());
    }
    let state = config
        .resolve_state_file()
        .and_then(|path| std::fs::read_to_string(path).ok());
    let meeting_idle = match std::fs::read_to_string(Config::runtime_dir().join("meeting_state")) {
        Ok(state) => state
            .lines()
            .next()
            .is_some_and(|value| matches!(value.trim(), "idle" | "stopped")),
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    };
    if meeting_idle && state.as_deref().is_some_and(|state| state.trim() == "idle") {
        Ok(())
    } else {
        Err("Daemon is busy or idle state cannot be verified. Finish or cancel the current utterance/meeting before explicitly restarting. No restart performed.".into())
    }
}

/// Runtime routing errors must identify the unavailable format, not the engine.
pub fn validate_config_backend(config: &Config) -> Result<(), String> {
    if let Some(parakeet) = config
        .parakeet
        .as_ref()
        .filter(|_| config.engine == TranscriptionEngine::Parakeet)
    {
        validate_mode("parakeet", &parakeet.model, parakeet.streaming)?;
    }
    if matches!(
        config.engine,
        TranscriptionEngine::Parakeet | TranscriptionEngine::Cohere
    ) {
        validate_backend(config.engine.name(), config.model_name())?;
    }
    if config.engine == TranscriptionEngine::Whisper
        && config.whisper.effective_mode() == crate::config::WhisperMode::Ctranslate2
    {
        validate_ctranslate2_config(&config.whisper)?;
    }
    if config.engine == TranscriptionEngine::Gguf {
        let gguf = config.gguf.as_ref().ok_or_else(|| {
            "GGUF engine selected but [gguf] config section is missing. Config unchanged."
                .to_string()
        })?;
        validate_backend("gguf", &gguf.model)?;
        validate_gguf_choice(
            &gguf.model,
            &gguf.architecture,
            &gguf.language,
            gguf.streaming,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_custom_checkpoint_and_missing_file_are_not_silently_replaced() {
        for engine in ["parakeet", "cohere"] {
            if !BackendCapabilities::compiled().supports(engine, "custom.gguf") {
                continue;
            }
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("custom.gguf");
            std::fs::write(&path, b"GGUFtest fixture, not inference weights").unwrap();
            let name = path.to_str().unwrap();
            assert_eq!(
                select_engine_model_in(engine, Some(name), directory.path()).unwrap(),
                name
            );
            std::fs::remove_file(&path).unwrap();
            assert!(select_engine_model_in(engine, Some(name), directory.path())
                .unwrap_err()
                .contains("missing"));
        }
    }

    #[test]
    fn incompatible_retained_model_selects_only_an_installed_supported_checkpoint() {
        for (engine, legacy) in [
            ("parakeet", "parakeet-tdt-0.6b-v2"),
            ("cohere", "cohere-transcribe-int8"),
        ] {
            let capabilities = BackendCapabilities::compiled();
            if !capabilities.supports(engine, "model.gguf") || capabilities.supports(engine, legacy)
            {
                continue;
            }
            let directory = tempfile::tempdir().unwrap();
            assert!(select_engine_model_in(engine, Some(legacy), directory.path()).is_err());
            let name = crate::model_catalog::default_model(engine);
            let checkpoint = crate::setup::model::find_gguf_model(name).unwrap();
            let file = std::fs::File::create(directory.path().join(name)).unwrap();
            file.set_len(checkpoint.size).unwrap();
            use std::io::Write;
            (&file).write_all(b"GGUF").unwrap();
            assert_eq!(
                select_engine_model_in(engine, Some(legacy), directory.path()).unwrap(),
                name
            );
        }
    }

    #[test]
    fn format_capabilities_preserve_explicit_legacy_and_custom_paths() {
        let legacy = BackendCapabilities {
            parakeet_onnx: true,
            parakeet_gguf: false,
            cohere_onnx: true,
            cohere_gguf: false,
            gguf: false,
        };
        let gguf = BackendCapabilities {
            parakeet_onnx: false,
            parakeet_gguf: true,
            cohere_onnx: false,
            cohere_gguf: true,
            gguf: true,
        };
        for engine in ["parakeet", "cohere"] {
            assert!(legacy.supports(engine, "/custom/legacy-model"));
            assert!(!legacy.supports(engine, "/custom/model.GGUF"));
            assert!(!gguf.supports(engine, "/custom/legacy-model"));
            assert!(gguf.supports(engine, "/custom/model.GGUF"));
        }
    }

    #[test]
    fn handy_models_validate_architecture_language_and_offline_mode() {
        assert!(validate_gguf_choice("Qwen3-ASR-0.6B-Q8_0.gguf", "qwen3_asr", "en", false).is_ok());
        assert!(
            validate_gguf_choice("gigaam-v3-e2e-rnnt-Q8_0.gguf", "qwen3_asr", "ru", false)
                .unwrap_err()
                .contains("gigaam")
        );
        assert!(
            validate_gguf_choice("moonshine-base-ja-Q8_0.gguf", "moonshine", "en", false)
                .unwrap_err()
                .contains("Japanese")
        );
        assert!(validate_gguf_choice(
            "moonshine-streaming-small-Q8_0.gguf",
            "moonshine_streaming",
            "en",
            true
        )
        .unwrap_err()
        .contains("offline only"));
        assert!(validate_gguf_choice(
            "nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf",
            "parakeet",
            "fr-FR",
            false
        )
        .is_ok());
    }

    #[test]
    fn ctranslate2_validation_checks_field_options_and_backend() {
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
        let err = ctranslate2_model_path_for("whisper.secondary_model", "base.en").unwrap_err();
        assert!(err.contains("whisper.secondary_model"), "{err}");

        let mut whisper = crate::config::WhisperConfig {
            mode: Some(crate::config::WhisperMode::Ctranslate2),
            model: model_dir.to_string_lossy().into_owned(),
            ..Default::default()
        };
        assert!(validate_ctranslate2_options(&whisper).is_ok());

        whisper.flash_attention = true;
        assert!(validate_ctranslate2_options(&whisper)
            .unwrap_err()
            .contains("CPU batch"));
        whisper.flash_attention = false;

        whisper.threads = Some(0);
        assert!(validate_ctranslate2_options(&whisper).is_err());
        whisper.threads = None;

        whisper.ctranslate2_compute_type = Some("float16".into());
        assert!(validate_ctranslate2_options(&whisper).is_err());
        whisper.ctranslate2_compute_type = Some("int8".into());

        let cfg = Config {
            whisper,
            ..Default::default()
        };
        let res = validate_config_backend(&cfg);
        assert_eq!(res.is_ok(), cfg!(feature = "ctranslate2"));
        if !cfg!(feature = "ctranslate2") {
            assert!(res.unwrap_err().contains("--features ctranslate2"));
        }
    }
}
