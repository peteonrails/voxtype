use super::parse::parse_config_salvaging;
use super::{
    AssemblyAiConfig, CohereConfig, Config, DeepgramConfig, EagerConfig, ElevenLabsConfig,
    GgufConfig, OpenVinoConfig, ParakeetConfig, RemoteAudioFormat, SonioxConfig,
    StreamingRecoveryConfig, TinyAsrConfig, VoxtypeCloudConfig, WhisperMode, XaiConfig,
};
use crate::error::VoxtypeError;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// `VOXTYPE_DRIVER_ORDER`, comma-separated like `--driver`.
pub(crate) fn parse_driver_order_env(value: &str) -> Result<Vec<super::OutputDriver>, String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(str::parse)
        .collect::<Result<Vec<_>, _>>()
        .and_then(|order| {
            if order.is_empty() {
                Err("no drivers named".to_string())
            } else {
                Ok(order)
            }
        })
}

/// Parse a boolean from an environment variable value.
/// Only "1" and "true" (case-insensitive) are truthy; everything else is falsy.
pub(crate) fn parse_bool_env(val: &str) -> bool {
    val == "1" || val.eq_ignore_ascii_case("true")
}

pub(crate) fn parse_remote_audio_format_env(value: &str) -> Option<RemoteAudioFormat> {
    match value.trim().to_ascii_lowercase().as_str() {
        "wav" => Some(RemoteAudioFormat::Wav),
        "opus" => Some(RemoteAudioFormat::Opus),
        _ => None,
    }
}

pub(crate) fn parse_remote_opus_bitrate_env(value: &str) -> Option<u32> {
    value
        .trim()
        .parse::<u32>()
        .ok()
        .map(|kbps| kbps.clamp(6, 300))
}

/// Where `VOXTYPE_*` overrides are read from: the process environment in
/// [`load_config`], a fixed table in tests (so they never touch the real
/// environment other tests read).
pub(crate) struct Env<'a> {
    lookup: &'a dyn Fn(&str) -> Option<OsString>,
}

impl<'a> Env<'a> {
    pub(crate) fn new(lookup: &'a dyn Fn(&str) -> Option<OsString>) -> Self {
        Self { lookup }
    }

    /// Like `std::env::var`: `None` when unset or not valid Unicode.
    pub(crate) fn var(&self, name: &str) -> Option<String> {
        (self.lookup)(name)?.into_string().ok()
    }

    /// Like `std::env::var_os`.
    pub(crate) fn var_os(&self, name: &str) -> Option<OsString> {
        (self.lookup)(name)
    }
}

/// Apply every environment override, one section at a time. Each section
/// owns its variables; the order here only matters for dictation setup,
/// engine, and its language, which come before the engine-specific sections.
fn apply_env_overrides(config: &mut Config, env: &Env) {
    config.apply_dictation_env(env);
    config.tray.apply_env(env);
    config.omarchy.apply_env(env);
    StreamingRecoveryConfig::apply_env(&mut config.streaming_recovery, env);
    config.history.apply_env(env);
    config.api.apply_env(env);
    config.hotkey.apply_env(env);
    config.whisper.apply_env(env);
    if config.inference.apply_env(env) {
        config.unload_after_idle_secs = None;
    }
    EagerConfig::apply_env(&mut config.eager, &config.whisper, env);
    config.apply_engine_env(env);
    ParakeetConfig::apply_env(&mut config.parakeet, env);
    CohereConfig::apply_env(&mut config.cohere, env);
    GgufConfig::apply_env(&mut config.gguf, env);
    TinyAsrConfig::apply_env(&mut config.tinyasr, env);
    OpenVinoConfig::apply_env(&mut config.openvino, env);
    config.audio.apply_env(env);
    config.output.apply_env(env);
    config.text.apply_env(env);
    config.vad.apply_env(env);
    config.meeting.apply_env(env);
    SonioxConfig::apply_env(&mut config.soniox, env);
    DeepgramConfig::apply_env(&mut config.deepgram, env);
    XaiConfig::apply_env(&mut config.xai, env);
    AssemblyAiConfig::apply_env(&mut config.assemblyai, env);
    ElevenLabsConfig::apply_env(&mut config.elevenlabs, env);
    VoxtypeCloudConfig::apply_env(&mut config.voxtype_cloud, env);
}

/// Parse `VOXTYPE_WHISPER_MODE` case-insensitively to match `--whisper-mode`.
#[cfg(test)]
fn parse_whisper_mode_env(raw: &str) -> Option<WhisperMode> {
    serde_json::from_value(serde_json::Value::String(raw.trim().to_ascii_lowercase())).ok()
}

/// Top-level tables that voxtype only reads nested elsewhere, as
/// `(name, where it belongs)`. Serde ignores them silently, which is how a
/// `[post_process]` meant for `[output.post_process]` never ran.
fn misplaced_sections(contents: &str) -> Vec<(String, String)> {
    let Ok(table) = contents.parse::<toml::Table>() else {
        return Vec::new();
    };
    table
        .iter()
        .filter(|(_, value)| value.is_table())
        .filter_map(|(name, _)| {
            super::schema::misplaced_section_home(name).map(|home| (name.clone(), home))
        })
        .collect()
}

pub fn load_config(path: Option<&Path>) -> Result<Config, VoxtypeError> {
    // Start with defaults
    let mut config = Config::default();

    // Determine config file path. If --config wasn't passed, walk the
    // documented lookup chain: user config -> /etc/voxtype/config.toml.
    let config_path = match path {
        Some(p) => Some(PathBuf::from(p)),
        None => Config::resolve_existing_path(),
    };

    // Load from file if it exists. Layer the user's TOML over a default-rendered
    // Config so partial sections inherit defaults for fields the user didn't set.
    // Without this, a user config containing only `[hotkey]` or `[audio.feedback]`
    // would fail with "missing field 'audio'" / "missing field 'device'", because
    // serde's per-field defaults only fill in what the user omitted at the *field*
    // level, not what they omitted at a parent-section level (#421).
    if let Some(ref path) = config_path {
        if path.exists() {
            tracing::debug!("Loading config from {:?}", path);
            let contents = std::fs::read_to_string(path)
                .map_err(|e| VoxtypeError::Config(format!("Failed to read config: {}", e)))?;

            // Salvage per section rather than refusing to start: one bad
            // value used to cost the user every other setting they had
            // (#646). A TOML syntax error is still fatal, because there is
            // nothing to salvage from a file we cannot parse at all.
            let (parsed, rejected) = parse_config_salvaging(&contents)
                .map_err(|e| VoxtypeError::Config(format!("Invalid config: {}", e)))?;
            config = parsed;
            if let Ok(table) = contents.parse::<toml::Table>() {
                if table
                    .get("output")
                    .and_then(|v| v.as_table())
                    .is_some_and(|t| t.contains_key("pre_type_delay_ms"))
                {
                    config.output.pre_type_delay_ms_explicit = true;
                }
            }

            for key in &rejected {
                // Names only. These sections hold API keys for the remote and
                // Soniox backends, so the values must never reach the log.
                tracing::warn!(
                    "Config section '{}' could not be read and is using defaults. \
                     Check it against `voxtype config schema`.",
                    key
                );
            }
            if !rejected.is_empty() {
                tracing::warn!(
                    "{} config section(s) were skipped: {}",
                    rejected.len(),
                    rejected.join(", ")
                );
            }
            for (name, home) in misplaced_sections(&contents) {
                tracing::warn!(
                    "Config section [{}] is ignored at the top level. \
                     Voxtype reads it as {}; move it there.",
                    name,
                    home
                );
            }
            if config.text.format_numbers && !cfg!(feature = "itn") {
                tracing::warn!(
                    "[text] format_numbers is set, but this build was compiled \
                     without the `itn` feature, so numbers are left as spoken. \
                     Rebuild with `--features itn` to use it."
                );
            }
            if config.text.language_is_malformed() {
                tracing::warn!(
                    "[text] language = {:?} is not a language code and is ignored. \
                     Use one such as \"en\", \"en-US\" or \"pt-BR\", or \"auto\".",
                    config.text.language
                );
            }
            // No punctuation_casing capability check here: helper binaries
            // such as voxtype-osd-quickshell load this config without the
            // engine features, so their build says nothing about the
            // engine's. TextProcessor warns from the transcribing binary.
        } else if is_symlink(path) {
            // A dangling link is still the user's config: never fall back to
            // the system file, which a later save would then try to write.
            match resolve_config_file(path) {
                Ok(target) => tracing::warn!(
                    "Config file {} is a symlink to {}, which does not exist. \
                     Using built-in defaults; saving a setting creates {}.",
                    path.display(),
                    target.display(),
                    target.display()
                ),
                Err(error) => tracing::warn!(
                    "Config file {} is a symlink that cannot be followed ({}). \
                     Using built-in defaults.",
                    path.display(),
                    error
                ),
            }
        } else {
            tracing::debug!("Config file not found at {:?}, using defaults", path);
        }
    } else {
        tracing::debug!("No config file found at user or system path, using built-in defaults");
    }

    // Which setup the file says plain dictation uses, before the
    // environment and the flags can move it.
    config.resolve_dictation();

    let process_env = |name: &str| std::env::var_os(name);
    apply_env_overrides(&mut config, &Env::new(&process_env));

    Ok(config)
}

/// Whether `path` itself is a symlink, whether or not its target exists.
pub(crate) fn is_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// The file a config path names once symlinks are followed: the target of
/// a link, the last target of a chain of links, or `path` itself.
///
/// Writers that replace the config by renaming a temp file over it must
/// rename over this path, or they replace a symlink (a GNU Stow or dotfiles
/// link) with a regular file and leave the real file stale. A relative link
/// target is taken from the link's own directory, as the kernel does. A
/// dangling link resolves to the missing file it points at, so a save
/// creates that file and the link starts working again.
pub fn resolve_config_file(path: &Path) -> std::io::Result<PathBuf> {
    // Linux's MAXSYMLINKS: the most links the kernel follows in one lookup.
    const MAX_LINKS: usize = 40;
    let mut current = path.to_path_buf();
    for _ in 0..MAX_LINKS {
        match std::fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                let target = std::fs::read_link(&current)?;
                // Join, never normalize: `..` must cross the link's real
                // directory, which a lexical cleanup would get wrong.
                current = match current.parent() {
                    Some(dir) => dir.join(target),
                    None => target,
                };
            }
            Ok(_) => return Ok(current),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(current),
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::from_raw_os_error(libc::ELOOP))
}

/// Save configuration to file
#[allow(dead_code)]
pub fn save_config(config: &Config, path: &Path) -> Result<(), VoxtypeError> {
    // Ensure parent directory exists
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| VoxtypeError::Config(format!("Failed to create config dir: {}", e)))?;
    }

    let contents = toml::to_string_pretty(config)
        .map_err(|e| VoxtypeError::Config(format!("Failed to serialize config: {}", e)))?;

    std::fs::write(path, contents)
        .map_err(|e| VoxtypeError::Config(format!("Failed to write config: {}", e)))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{
        DictationSource, ElevenLabsCommitStrategy, ElevenLabsMode, ElevenLabsRegion,
        LanguageConfig, OutputDriver, OutputMode, StreamingCommit, TranscriptionEngine,
    };
    use super::*;

    /// An environment holding only `vars`.
    fn env_of(vars: &[(&str, &str)]) -> Config {
        let vars: Vec<(String, OsString)> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), OsString::from(v)))
            .collect();
        let lookup = move |name: &str| vars.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
        let mut config = Config::default();
        apply_env_overrides(&mut config, &Env::new(&lookup));
        config
    }

    /// How one variable is checked: a boolean is set both ways, so the
    /// check holds whatever the default is; any other value is set once.
    enum Case {
        Flag(&'static str, fn(&Config) -> bool),
        Value(&'static str, &'static str, fn(&Config) -> bool),
    }

    fn env_cases() -> Vec<Case> {
        use Case::{Flag, Value};
        vec![
            Value("VOXTYPE_LOCAL_ENGINE", "parakeet", |c| {
                c.dictation.local_engine.as_deref() == Some("parakeet")
            }),
            Flag("VOXTYPE_LOCAL_FALLBACK", |c| c.dictation.local_fallback),
            Flag("VOXTYPE_FALLBACK_ON_EMPTY", |c| {
                c.dictation.fallback_on_empty
            }),
            Value("VOXTYPE_CLOUD_ENGINE", "deepgram", |c| {
                c.dictation.cloud_engine.as_deref() == Some("deepgram")
            }),
            Value("VOXTYPE_DICTATION_SOURCE", "cloud", |c| {
                c.dictation.source == Some(DictationSource::Cloud)
            }),
            Flag("VOXTYPE_TRAY_ENABLED", |c| c.tray.enabled),
            Flag("VOXTYPE_OMARCHY_LINK_SETTINGS_PLUGIN", |c| {
                c.omarchy.link_settings_plugin
            }),
            Flag("VOXTYPE_STREAMING_RECOVERY", |c| {
                c.streaming_recovery.as_ref().unwrap().enabled
            }),
            Value("VOXTYPE_STREAMING_STOP_TIMEOUT_SECS", "500", |c| {
                c.streaming_recovery.as_ref().unwrap().stop_timeout_secs == 120
            }),
            Flag("VOXTYPE_EAGER_ENABLED", |c| {
                c.eager.as_ref().unwrap().enabled
            }),
            Flag("VOXTYPE_EAGER_PROCESSING", |c| {
                c.eager.as_ref().unwrap().enabled
            }),
            Value("VOXTYPE_EAGER_CHUNK_SECS", "3.5", |c| {
                c.eager.as_ref().unwrap().chunk_secs == 3.5
            }),
            Value("VOXTYPE_UNLOAD_AFTER_IDLE_SECS", "900", |c| {
                c.unload_after_idle_secs() == 900 && c.inference.unload_after_idle_secs == 900
            }),
            Flag("VOXTYPE_HISTORY_ENABLED", |c| c.history.enabled),
            Flag("VOXTYPE_HISTORY_PAUSED", |c| c.history.paused),
            Value("VOXTYPE_HISTORY_RETENTION_DAYS", " 45 ", |c| {
                c.history.retention_days == 45
            }),
            Value("VOXTYPE_HISTORY_EXCLUDE_APPS", "firefox, slack", |c| {
                c.history.exclude_apps == super::super::parse_history_app_list("firefox, slack")
            }),
            Flag("VOXTYPE_HISTORY_RECORD_APP", |c| c.history.record_app),
            Flag("VOXTYPE_HISTORY_RECORD_WINDOW_TITLE", |c| {
                c.history.record_window_title
            }),
            Flag("VOXTYPE_API_ENABLED", |c| c.api.enabled),
            Value("VOXTYPE_API_HOST", " 0.0.0.0 ", |c| c.api.host == "0.0.0.0"),
            Value("VOXTYPE_API_PORT", "9001", |c| c.api.port == 9001),
            Value("VOXTYPE_API_MAX_UPLOAD_MB", "40", |c| {
                c.api.max_upload_mb == 40
            }),
            Value("VOXTYPE_API_MAX_AUDIO_SECS", "600", |c| {
                c.api.max_audio_secs == 600
            }),
            Value("VOXTYPE_API_KEY_FILE", " /tmp/api-key ", |c| {
                c.api.api_key_file.as_deref() == Some("/tmp/api-key")
            }),
            Value("VOXTYPE_API_MAX_QUEUED_REQUESTS", "12", |c| {
                c.api.max_queued_requests == 12
            }),
            Value("VOXTYPE_HOTKEY", "F13", |c| c.hotkey.key == "F13"),
            Value("VOXTYPE_HOTKEY_ADDITIONAL_KEYS", "RIGHTALT, F14", |c| {
                c.hotkey.additional_keys == vec!["RIGHTALT", "F14"]
            }),
            Flag("VOXTYPE_HOTKEY_ENABLED", |c| c.hotkey.enabled),
            Value("VOXTYPE_CANCEL_KEY", "ESC", |c| {
                c.hotkey.cancel_key.as_deref() == Some("ESC")
            }),
            Value("VOXTYPE_PASTE_LAST_KEY", "F14", |c| {
                c.hotkey.paste_last_key.as_deref() == Some("F14")
            }),
            Value("VOXTYPE_MODEL", "tiny.en", |c| c.whisper.model == "tiny.en"),
            Value("VOXTYPE_ENGINE", "parakeet", |c| {
                c.engine == TranscriptionEngine::Parakeet
            }),
            Value("VOXTYPE_LANGUAGE", "fr", |c| {
                c.whisper.language == LanguageConfig::from_comma_separated("fr")
            }),
            Value("VOXTYPE_LANGUAGE_WEIGHTS", " EN = 1.0 , pl = 0.5 ", |c| {
                c.whisper.language_weights
                    == std::collections::BTreeMap::from([
                        ("en".to_string(), 1.0),
                        ("pl".to_string(), 0.5),
                    ])
            }),
            Value("VOXTYPE_GGUF_MODEL", "custom.gguf", |c| {
                c.gguf.as_ref().unwrap().model == "custom.gguf"
            }),
            Value("VOXTYPE_PARAKEET_STREAMING", "window", |c| {
                c.parakeet.as_ref().unwrap().streaming
                    == super::super::ParakeetStreamingMode::Window
            }),
            Flag("VOXTYPE_COHERE_STREAMING", |c| {
                c.cohere.as_ref().unwrap().streaming
            }),
            Value("VOXTYPE_GGUF_ARCHITECTURE", "parakeet", |c| {
                c.gguf.as_ref().unwrap().architecture == "parakeet"
            }),
            Value("VOXTYPE_GGUF_LANGUAGE", "de", |c| {
                c.gguf.as_ref().unwrap().language == "de"
            }),
            Value("VOXTYPE_GGUF_BACKEND", "vulkan", |c| {
                c.gguf.as_ref().unwrap().gguf_backend == "vulkan"
            }),
            Value("VOXTYPE_GGUF_THREADS", "3", |c| {
                c.gguf.as_ref().unwrap().threads == Some(3)
            }),
            Flag("VOXTYPE_GGUF_ON_DEMAND_LOADING", |c| {
                c.gguf.as_ref().unwrap().on_demand_loading
            }),
            Flag("VOXTYPE_GGUF_STREAMING", |c| {
                c.gguf.as_ref().unwrap().streaming
            }),
            Value("VOXTYPE_TINYASR_MODEL", "fr-de.tzf", |c| {
                c.tinyasr.as_ref().unwrap().model == "fr-de.tzf"
            }),
            Value("VOXTYPE_TINYASR_LANGUAGE", "en,ru", |c| {
                c.tinyasr.as_ref().unwrap().language
                    == LanguageConfig::from_comma_separated("en,ru")
            }),
            Value("VOXTYPE_TINYASR_INITIAL_PROMPT", "Voxtype, PipeWire", |c| {
                c.tinyasr.as_ref().unwrap().initial_prompt.as_deref() == Some("Voxtype, PipeWire")
            }),
            Value("VOXTYPE_TINYASR_BEAM_SIZE", "2", |c| {
                c.tinyasr.as_ref().unwrap().beam_size == 2
            }),
            Flag("VOXTYPE_TINYASR_STREAMING", |c| {
                c.tinyasr.as_ref().unwrap().streaming
            }),
            Value("VOXTYPE_TINYASR_THREADS", "4", |c| {
                c.tinyasr.as_ref().unwrap().threads == Some(4)
            }),
            Flag("VOXTYPE_TINYASR_ON_DEMAND_LOADING", |c| {
                c.tinyasr.as_ref().unwrap().on_demand_loading
            }),
            Flag("VOXTYPE_TRANSLATE", |c| c.whisper.translate),
            Value("VOXTYPE_THREADS", "5", |c| c.whisper.threads == Some(5)),
            Flag("VOXTYPE_GPU_ISOLATION", |c| c.whisper.gpu_isolation),
            Value("VOXTYPE_GPU_DEVICE", "1", |c| {
                c.whisper.gpu_device == Some(1)
            }),
            Flag("VOXTYPE_FLASH_ATTENTION", |c| c.whisper.flash_attention),
            Flag("VOXTYPE_ON_DEMAND_LOADING", |c| c.whisper.on_demand_loading),
            Value("VOXTYPE_OPENVINO_DIR", "/opt/openvino", |c| {
                c.openvino.as_ref().unwrap().openvino_dir.as_deref() == Some("/opt/openvino")
            }),
            Value("VOXTYPE_REMOTE_ENDPOINT", "http://stt.local:8080", |c| {
                c.whisper.remote_endpoint.as_deref() == Some("http://stt.local:8080")
            }),
            Value("VOXTYPE_REMOTE_PATH", "/v1/custom", |c| {
                c.whisper.remote_path.as_deref() == Some("/v1/custom")
            }),
            Value("VOXTYPE_REMOTE_PROVIDER", "groq", |c| {
                c.whisper.remote_provider.as_deref() == Some("groq")
            }),
            Value("VOXTYPE_REMOTE_API_KEY_FILE", "/tmp/remote-key", |c| {
                c.whisper.remote_api_key_file.as_deref() == Some("/tmp/remote-key")
            }),
            Value("VOXTYPE_REMOTE_MODEL", "whisper-large-v3", |c| {
                c.whisper.remote_model.as_deref() == Some("whisper-large-v3")
            }),
            Value("VOXTYPE_REMOTE_KEYWORDS", " Voxtype , , PipeWire ", |c| {
                c.whisper.remote_keywords == vec!["Voxtype", "PipeWire"]
            }),
            Value("VOXTYPE_REMOTE_TIMEOUT_SECS", "45", |c| {
                c.whisper.remote_timeout_secs == Some(45)
            }),
            Flag("VOXTYPE_REMOTE_FALLBACK", |c| c.whisper.remote_fallback),
            Flag("VOXTYPE_REMOTE_SEND_AUTO_LANGUAGE", |c| {
                c.whisper.remote_send_auto_language
            }),
            Value("VOXTYPE_WHISPER_API_KEY", "sk-test", |c| {
                c.whisper.remote_api_key.as_deref() == Some("sk-test")
            }),
            Value("VOXTYPE_REMOTE_AUDIO_FORMAT", "opus", |c| {
                c.whisper.remote_audio_format == RemoteAudioFormat::Opus
            }),
            Value("VOXTYPE_REMOTE_OPUS_BITRATE_KBPS", "48", |c| {
                c.whisper.remote_opus_bitrate_kbps == 48
            }),
            Value("VOXTYPE_AUDIO_DEVICE", "hw:1", |c| c.audio.device == "hw:1"),
            Value("VOXTYPE_MAX_DURATION_SECS", "42", |c| {
                c.audio.max_duration_secs == 42
            }),
            Flag("VOXTYPE_AUDIO_FEEDBACK", |c| c.audio.feedback.enabled),
            Flag("VOXTYPE_KEEP_FAILED_RECORDINGS", |c| {
                c.audio.keep_failed_recordings
            }),
            Flag("VOXTYPE_PAUSE_MEDIA", |c| c.audio.pause_media),
            Flag("VOXTYPE_DUCK_MEDIA", |c| c.audio.duck_media),
            Value("VOXTYPE_DUCK_MEDIA_VOLUME_PERCENT", "200", |c| {
                c.audio.duck_media_volume_percent == 150
            }),
            Value("VOXTYPE_DUCK_MEDIA_FADE_MS", "321", |c| {
                c.audio.duck_media_fade_ms == 321
            }),
            Flag("VOXTYPE_DEAD_INPUT_DETECTION", |c| {
                c.audio.dead_input.enabled
            }),
            Value("VOXTYPE_DEAD_INPUT_WINDOW_MS", "1234", |c| {
                c.audio.dead_input.window_ms == 1234
            }),
            Value("VOXTYPE_DEAD_INPUT_THRESHOLD_DBFS", "-55.5", |c| {
                c.audio.dead_input.threshold_dbfs == -55.5
            }),
            Value("VOXTYPE_STREAMING_COMMIT", "on_stop", |c| {
                c.output.streaming_commit == StreamingCommit::OnStop
            }),
            Value("VOXTYPE_STREAMING_PREVIEW_FILE", "/tmp/preview.txt", |c| {
                c.output.streaming_preview_file.as_deref() == Some("/tmp/preview.txt")
            }),
            Flag("VOXTYPE_STREAMING_FINAL_PASS", |c| {
                c.output.streaming_final_pass
            }),
            Value("VOXTYPE_OUTPUT_MODE", "Paste", |c| {
                c.output.mode == OutputMode::Paste
            }),
            Value("VOXTYPE_APPEND_TEXT", " ", |c| {
                c.output.append_text.as_deref() == Some(" ")
            }),
            Value("VOXTYPE_WTYPE_SHIFT_PREFIX", "true", |c| {
                c.output.wtype_shift_prefix
            }),
            Flag("VOXTYPE_AUTO_SUBMIT", |c| c.output.auto_submit),
            Flag("VOXTYPE_SHIFT_ENTER_NEWLINES", |c| {
                c.output.shift_enter_newlines
            }),
            Value("VOXTYPE_PRE_TYPE_DELAY", "77", |c| {
                c.output.pre_type_delay_ms == 77 && c.output.pre_type_delay_ms_explicit
            }),
            Value("VOXTYPE_TYPE_DELAY", "9", |c| c.output.type_delay_ms == 9),
            Flag("VOXTYPE_FALLBACK_TO_CLIPBOARD", |c| {
                c.output.fallback_to_clipboard
            }),
            Flag("VOXTYPE_KEEP_UNDELIVERED_TEXT", |c| {
                c.output.keep_undelivered_text
            }),
            Value("VOXTYPE_DRIVER_ORDER", "dotool, clipboard", |c| {
                c.output.driver_order.as_deref()
                    == Some(&[OutputDriver::Dotool, OutputDriver::Clipboard][..])
            }),
            Value("VOXTYPE_PASTE_KEYS", "ctrl+v", |c| {
                c.output.paste_keys.as_deref() == Some("ctrl+v")
            }),
            Value("VOXTYPE_PASTE_KEYS_TERMINAL", "ctrl+shift+v", |c| {
                c.output.paste_keys_terminal.as_deref() == Some("ctrl+shift+v")
            }),
            Value("VOXTYPE_DOTOOL_XKB_LAYOUT", "de", |c| {
                c.output.dotool_xkb_layout.as_deref() == Some("de")
            }),
            Value("VOXTYPE_DOTOOL_XKB_VARIANT", "nodeadkeys", |c| {
                c.output.dotool_xkb_variant.as_deref() == Some("nodeadkeys")
            }),
            Value("VOXTYPE_EITYPE_XKB_LAYOUT", "ru", |c| {
                c.output.eitype_xkb_layout.as_deref() == Some("ru")
            }),
            Value("VOXTYPE_EITYPE_XKB_VARIANT", "phonetic", |c| {
                c.output.eitype_xkb_variant.as_deref() == Some("phonetic")
            }),
            Flag("VOXTYPE_RESTORE_CLIPBOARD", |c| c.output.restore_clipboard),
            Value("VOXTYPE_RESTORE_CLIPBOARD_DELAY_MS", "555", |c| {
                c.output.restore_clipboard_delay_ms == 555
            }),
            Value("VOXTYPE_WL_IME_TYPE_TIMEOUT_MS", "1500", |c| {
                c.output.wl_ime_type_timeout_ms == 1500
            }),
            Flag("VOXTYPE_HYPRLAND_REQUIRE_ORIGINAL_WINDOW", |c| {
                c.output.hyprland_require_original_window
            }),
            Flag("VOXTYPE_POST_PROCESS", |c| c.output.post_process_enabled),
            Flag("VOXTYPE_SPOKEN_PUNCTUATION", |c| c.text.spoken_punctuation),
            Flag("VOXTYPE_STRIP_MODEL_PUNCTUATION", |c| {
                c.text.strip_model_punctuation
            }),
            Flag("VOXTYPE_GPU_REQUIRED", |c| c.whisper.gpu_required),
            Flag("VOXTYPE_WAIT_FOR_DEVICE", |c| c.audio.wait_for_device),
            Value("VOXTYPE_AUDIO_WARM_MIC_SECS", "45", |c| {
                c.audio.warm_mic_secs == 45
            }),
            Value("VOXTYPE_AUDIO_WARM_MIC_SECS", "999", |c| {
                c.audio.warm_mic_secs == 120
            }),
            Value("VOXTYPE_AUDIO_PRE_ROLL_MS", "400", |c| {
                c.audio.pre_roll_ms == 400
            }),
            Value("VOXTYPE_AUDIO_PRE_ROLL_MS", "5000", |c| {
                c.audio.pre_roll_ms == 2000
            }),
            Value("VOXTYPE_UINPUT_XKB_LAYOUT", "de", |c| {
                c.output.uinput_xkb_layout.as_deref() == Some("de")
            }),
            Value("VOXTYPE_UINPUT_XKB_VARIANT", "nodeadkeys", |c| {
                c.output.uinput_xkb_variant.as_deref() == Some("nodeadkeys")
            }),
            Value("VOXTYPE_UINPUT_READY_COMMAND", "/usr/bin/true", |c| {
                c.output.uinput_ready_command.as_deref() == Some("/usr/bin/true")
            }),
            Flag("VOXTYPE_LARD_DISFLUENCY", |c| c.text.lard_disfluency),
            Value("VOXTYPE_LARD_MODEL_PATH", "/models/lard.onnx", |c| {
                c.text.lard_model_path.as_deref() == Some(Path::new("/models/lard.onnx"))
            }),
            Value("VOXTYPE_TEXT_LANGUAGE", "de", |c| c.text.language == "de"),
            Flag("VOXTYPE_PUNCTUATION_CASING", |c| c.text.punctuation_casing),
            Flag("VOXTYPE_SMART_AUTO_SUBMIT", |c| c.text.smart_auto_submit),
            Flag("VOXTYPE_FILTER_FILLERS", |c| c.text.filter_filler_words),
            Flag("VOXTYPE_COLLAPSE_RESTARTS", |c| c.text.collapse_restarts),
            Flag("VOXTYPE_REPAIR_SENTENCE_BREAKS", |c| {
                c.text.repair_sentence_breaks
            }),
            Flag("VOXTYPE_FORMAT_NUMBERS", |c| c.text.format_numbers),
            Flag("VOXTYPE_VAD_STREAMING_CHECK", |c| c.vad.streaming_check),
            Flag("VOXTYPE_MEETING_ANNOUNCE_RECORDING", |c| {
                c.meeting.announce_recording
            }),
            Value("VOXTYPE_MEETING_ANNOUNCEMENT_VOICE", " Alba ", |c| {
                c.meeting.announcement_voice == "alba"
            }),
            Value("VOXTYPE_MEETING_ANNOUNCEMENT_VOLUME", "0.5", |c| {
                c.meeting.announcement_volume == 0.5
            }),
            Value("VOXTYPE_MEETING_SPEAKER_NAMES", "off", |c| {
                c.meeting.speaker_names == "off"
            }),
            Value(
                "VOXTYPE_MEETING_SPEAKER_EVENTS",
                " /tmp/speakers.jsonl ",
                |c| c.meeting.speaker_events_path == "/tmp/speakers.jsonl",
            ),
            Value(
                "VOXTYPE_MEETING_ANNOUNCEMENT_FILE",
                "/tmp/notice.wav",
                |c| c.meeting.announcement_file.as_deref() == Some("/tmp/notice.wav"),
            ),
            Value("SONIOX_API_KEY", "secret", |c| {
                c.soniox.as_ref().unwrap().api_key.as_deref() == Some("secret")
            }),
            Value("VOXTYPE_SONIOX_REGION", "eu", |c| {
                c.soniox.as_ref().unwrap().region == "eu"
            }),
            Value("VOXTYPE_DEEPGRAM_API_KEY_FILE", "/tmp/dg-key", |c| {
                c.deepgram.as_ref().unwrap().api_key_file.as_deref() == Some("/tmp/dg-key")
            }),
            Value("VOXTYPE_XAI_API_KEY_FILE", "/tmp/xai-key", |c| {
                c.xai.as_ref().unwrap().api_key_file.as_deref() == Some("/tmp/xai-key")
            }),
            Value("VOXTYPE_XAI_ENDPOINT", "https://xai.example", |c| {
                c.xai.as_ref().unwrap().endpoint.as_deref() == Some("https://xai.example")
            }),
            Flag("VOXTYPE_XAI_FORMAT", |c| c.xai.as_ref().unwrap().format),
            Value("VOXTYPE_XAI_TIMEOUT_SECS", "75", |c| {
                c.xai.as_ref().unwrap().timeout_secs == Some(75)
            }),
            Value("VOXTYPE_ASSEMBLYAI_API_KEY_FILE", "/tmp/aai-key", |c| {
                c.assemblyai.as_ref().unwrap().api_key_file.as_deref() == Some("/tmp/aai-key")
            }),
            Flag("VOXTYPE_ASSEMBLYAI_CLEANUP", |c| {
                c.assemblyai.as_ref().unwrap().cleanup
            }),
            Value("VOXTYPE_ASSEMBLYAI_ENDPOINT", "https://aai.example", |c| {
                c.assemblyai.as_ref().unwrap().endpoint == "https://aai.example"
            }),
            Value("VOXTYPE_ASSEMBLYAI_TIMEOUT_SECS", "120", |c| {
                c.assemblyai.as_ref().unwrap().timeout_secs == 120
            }),
            Value("VOXTYPE_ASSEMBLYAI_STT_PROMPT", "Voxtype", |c| {
                c.assemblyai.as_ref().unwrap().stt_prompt.as_deref() == Some("Voxtype")
            }),
            Value("VOXTYPE_ASSEMBLYAI_LLM_INSTRUCTION", "Bullets", |c| {
                c.assemblyai.as_ref().unwrap().llm_instruction.as_deref() == Some("Bullets")
            }),
            Value("VOXTYPE_ASSEMBLYAI_REWRITE_MODE", "fast", |c| {
                c.assemblyai.as_ref().unwrap().rewrite_mode.as_deref() == Some("fast")
            }),
            Value("VOXTYPE_ELEVENLABS_API_KEY_FILE", "/tmp/el-key", |c| {
                c.elevenlabs.as_ref().unwrap().api_key_file.as_deref() == Some("/tmp/el-key")
            }),
            Value("VOXTYPE_ELEVENLABS_REGION", "eu", |c| {
                c.elevenlabs.as_ref().unwrap().region == ElevenLabsRegion::Eu
            }),
            Value("VOXTYPE_ELEVENLABS_LANGUAGE", "de", |c| {
                c.elevenlabs.as_ref().unwrap().language_code.as_deref() == Some("de")
            }),
            Value("VOXTYPE_ELEVENLABS_SECONDARY_LANGUAGES", "ru, fr", |c| {
                c.elevenlabs.as_ref().unwrap().secondary_language_codes
                    == vec!["ru".to_string(), "fr".to_string()]
            }),
            Value("VOXTYPE_ELEVENLABS_MODE", "batch", |c| {
                c.elevenlabs.as_ref().unwrap().mode == ElevenLabsMode::Batch
            }),
            Value("VOXTYPE_ELEVENLABS_MODEL", "scribe_v4", |c| {
                c.elevenlabs.as_ref().unwrap().model == "scribe_v4"
            }),
            Value("VOXTYPE_ELEVENLABS_REALTIME_MODEL", "scribe_v4_live", |c| {
                c.elevenlabs.as_ref().unwrap().realtime_model == "scribe_v4_live"
            }),
            Value("VOXTYPE_ELEVENLABS_COMMIT_STRATEGY", "manual", |c| {
                c.elevenlabs.as_ref().unwrap().commit_strategy == ElevenLabsCommitStrategy::Manual
            }),
            Flag("VOXTYPE_ELEVENLABS_NO_VERBATIM", |c| {
                c.elevenlabs.as_ref().unwrap().no_verbatim
            }),
            Value(
                "VOXTYPE_ELEVENLABS_VAD_SILENCE_THRESHOLD_SECS",
                "0.75",
                |c| c.elevenlabs.as_ref().unwrap().vad_silence_threshold_secs == 0.75,
            ),
            Value(
                "VOXTYPE_CLOUD_ENDPOINT",
                "https://api-staging.voxtype.io",
                |c| {
                    c.voxtype_cloud.as_ref().unwrap().endpoint.as_deref()
                        == Some("https://api-staging.voxtype.io")
                },
            ),
            Value("VOXTYPE_CLOUD_MODEL", "gigaam-v4", |c| {
                c.voxtype_cloud.as_ref().unwrap().model == "gigaam-v4"
            }),
            Value("VOXTYPE_CLOUD_LANGUAGE", "es", |c| {
                c.voxtype_cloud.as_ref().unwrap().language.as_deref() == Some("es")
            }),
            Value("VOXTYPE_CLOUD_TIMEOUT_SECS", "240", |c| {
                c.voxtype_cloud.as_ref().unwrap().timeout_secs == Some(240)
            }),
            Flag("VOXTYPE_CLOUD_ALLOW_CUSTOM_ENDPOINT", |c| {
                c.voxtype_cloud.as_ref().unwrap().allow_custom_endpoint
            }),
        ]
    }

    fn case_name(case: &Case) -> &'static str {
        match case {
            Case::Flag(name, _) | Case::Value(name, _, _) => name,
        }
    }

    #[test]
    fn every_env_var_applies_to_its_field() {
        for case in env_cases() {
            match case {
                Case::Flag(name, read) => {
                    for (value, want) in [("1", true), ("TRUE", true), ("0", false), ("no", false)]
                    {
                        let config = env_of(&[(name, value)]);
                        assert_eq!(read(&config), want, "{name}={value:?}");
                    }
                }
                Case::Value(name, value, holds) => {
                    assert!(holds(&env_of(&[(name, value)])), "{name}={value:?}");
                }
            }
        }
    }

    /// Every variable a section reads is in the table above, so a new one
    /// fails here until it has a case.
    #[test]
    fn every_env_var_read_has_a_case() {
        let sources = [
            include_str!("root.rs"),
            include_str!("inference.rs"),
            include_str!("streaming.rs"),
            include_str!("eager.rs"),
            include_str!("history.rs"),
            include_str!("api.rs"),
            include_str!("hotkey.rs"),
            include_str!("whisper.rs"),
            include_str!("engines/parakeet.rs"),
            include_str!("engines/cohere.rs"),
            include_str!("engines/gguf.rs"),
            include_str!("engines/tinyasr.rs"),
            include_str!("engines/openvino.rs"),
            include_str!("engines/soniox.rs"),
            include_str!("engines/deepgram.rs"),
            include_str!("engines/xai.rs"),
            include_str!("engines/assemblyai.rs"),
            include_str!("engines/elevenlabs.rs"),
            include_str!("engines/voxtype_cloud.rs"),
            include_str!("audio.rs"),
            include_str!("output.rs"),
            include_str!("text.rs"),
            include_str!("vad.rs"),
            include_str!("meeting.rs"),
        ];
        let mut read = std::collections::BTreeSet::new();
        for source in sources {
            for prefix in ["env.var(\"", "env.var_os(\"", ".var(\""] {
                for (i, _) in source.match_indices(prefix) {
                    let rest = &source[i + prefix.len()..];
                    read.insert(&rest[..rest.find('"').unwrap()]);
                }
            }
        }
        let covered: std::collections::BTreeSet<&str> = env_cases().iter().map(case_name).collect();
        assert_eq!(read, covered);
    }

    #[test]
    fn optional_sections_appear_only_when_their_variables_are_set() {
        let config = env_of(&[]);
        assert!(config.streaming_recovery.is_none());
        assert!(config.eager.is_none());
        assert!(config.parakeet.is_none());
        assert!(config.cohere.is_none());
        assert!(config.gguf.is_none());
        assert!(config.openvino.is_none());
        assert!(config.soniox.is_none());
        assert!(config.deepgram.is_none());
        assert!(config.xai.is_none());
        assert!(config.assemblyai.is_none());
        assert!(config.elevenlabs.is_none());
        assert!(config.voxtype_cloud.is_none());
    }

    #[test]
    fn unparseable_numbers_leave_the_default() {
        let default = Config::default();
        let config = env_of(&[
            ("VOXTYPE_THREADS", "many"),
            ("VOXTYPE_MAX_DURATION_SECS", "-1"),
            ("VOXTYPE_HISTORY_RETENTION_DAYS", "a week"),
            ("VOXTYPE_ENGINE", "bogus"),
        ]);
        assert_eq!(config.whisper.threads, default.whisper.threads);
        assert_eq!(
            config.audio.max_duration_secs,
            default.audio.max_duration_secs
        );
        assert_eq!(
            config.history.retention_days,
            default.history.retention_days
        );
        assert_eq!(config.engine, default.engine);
    }

    /// The engine is chosen before its language is applied, and the GGUF
    /// language variable still wins over `VOXTYPE_LANGUAGE` (#860).
    #[test]
    fn engine_then_language_then_engine_specific_language() {
        let config = env_of(&[("VOXTYPE_ENGINE", "gguf"), ("VOXTYPE_LANGUAGE", "fr")]);
        assert_eq!(config.gguf.as_ref().unwrap().language, "fr");
        let config = env_of(&[
            ("VOXTYPE_ENGINE", "gguf"),
            ("VOXTYPE_LANGUAGE", "fr"),
            ("VOXTYPE_GGUF_LANGUAGE", "de"),
        ]);
        assert_eq!(config.gguf.as_ref().unwrap().language, "de");
    }

    /// The real environment is read through `std::env::var`, so a value
    /// that is not Unicode is ignored, and `var_os` keeps it for paths.
    #[test]
    fn non_unicode_values_are_ignored_except_for_paths() {
        use std::os::unix::ffi::OsStringExt;
        let bad = OsString::from_vec(vec![0x66, 0xff, 0x6f]);
        let lookup = move |_: &str| Some(bad.clone());
        let env = Env::new(&lookup);
        assert_eq!(env.var("VOXTYPE_HOTKEY"), None);
        assert!(env.var_os("VOXTYPE_LARD_MODEL_PATH").is_some());
    }

    #[test]
    fn voxtype_cloud_env_overrides_the_config_section() {
        let config = env_of(&[]);
        assert!(
            config.voxtype_cloud.is_none(),
            "no variable leaves the section unset"
        );

        let mut config = env_of(&[
            ("VOXTYPE_CLOUD_ENDPOINT", "https://api-staging.voxtype.io"),
            ("VOXTYPE_CLOUD_MODEL", "gigaam-v4"),
        ]);
        let cloud = config.voxtype_cloud.as_ref().unwrap();
        assert_eq!(
            cloud.endpoint.as_deref(),
            Some("https://api-staging.voxtype.io")
        );
        assert_eq!(cloud.model, "gigaam-v4");
        assert_eq!(cloud.language, None);
        assert!(!cloud.bridge, "the rest of the section keeps its defaults");

        // An empty model is ignored rather than sent; an empty endpoint or
        // language clears back to the default.
        let lookup = |var: &str| match var {
            "VOXTYPE_CLOUD_MODEL" | "VOXTYPE_CLOUD_ENDPOINT" => Some(OsString::from(" ")),
            _ => None,
        };
        VoxtypeCloudConfig::apply_env(&mut config.voxtype_cloud, &Env::new(&lookup));
        let cloud = config.voxtype_cloud.as_ref().unwrap();
        assert_eq!(cloud.model, "gigaam-v4");
        assert_eq!(cloud.endpoint, None);
    }

    #[test]
    fn voxtype_cloud_timeout_env_overrides_the_default() {
        let config = env_of(&[("VOXTYPE_CLOUD_TIMEOUT_SECS", "240")]);
        let cloud = config.voxtype_cloud.as_ref().unwrap();
        assert_eq!(cloud.timeout(), std::time::Duration::from_secs(240));

        let config = env_of(&[("VOXTYPE_CLOUD_TIMEOUT_SECS", "soon")]);
        assert!(config.voxtype_cloud.is_none(), "a bad value is ignored");
        assert_eq!(
            crate::config::VoxtypeCloudConfig::default().timeout(),
            std::time::Duration::from_secs(180)
        );
    }

    #[test]
    fn driver_order_env_parses_like_the_cli_flag() {
        assert_eq!(
            parse_driver_order_env("hyprland, wtype").unwrap(),
            vec![OutputDriver::Hyprland, OutputDriver::Wtype]
        );
        assert!(parse_driver_order_env("hyprland,bogus").is_err());
        assert!(parse_driver_order_env(" , ").is_err());
    }

    #[test]
    fn top_level_post_process_is_flagged_with_its_real_home() {
        let config = "[output]\nmode = \"type\"\n\n[post_process]\ncommand = \"sed 's/uh, //g'\"\n";
        assert_eq!(
            misplaced_sections(config),
            vec![(
                "post_process".to_string(),
                "[output.post_process]".to_string()
            )]
        );
    }

    #[test]
    fn real_and_unknown_sections_are_not_flagged() {
        // [audio] is a real top-level section even though [meeting.audio]
        // also exists; an unknown section stays silently ignored as before.
        let config = "[audio]\ndevice = \"default\"\n\n[output.post_process]\ncommand = \"cat\"\n\n[meeting.audio]\nloopback_device = \"auto\"\n\n[some_removed_section]\nx = 1\n";
        assert!(misplaced_sections(config).is_empty());
    }

    #[test]
    fn misplaced_nested_sections_name_their_parent() {
        assert_eq!(
            super::super::schema::misplaced_section_home("notification").as_deref(),
            Some("[output.notification]")
        );
        assert_eq!(
            super::super::schema::misplaced_section_home("whisper"),
            None
        );
    }

    #[test]
    fn remote_audio_env_parsers_accept_known_values() {
        assert_eq!(
            parse_remote_audio_format_env(" WAV "),
            Some(RemoteAudioFormat::Wav)
        );
        assert_eq!(
            parse_remote_audio_format_env("Opus"),
            Some(RemoteAudioFormat::Opus)
        );
        assert_eq!(parse_remote_audio_format_env("mp3"), None);
        assert_eq!(parse_remote_opus_bitrate_env("24"), Some(24));
        assert_eq!(parse_remote_opus_bitrate_env("2"), Some(6));
        assert_eq!(parse_remote_opus_bitrate_env("999"), Some(300));
        assert_eq!(parse_remote_opus_bitrate_env("fast"), None);
    }

    #[test]
    fn test_load_config_explicit_path() {
        // Explicit --config should always be used regardless of fallback.
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.toml");
        std::fs::write(
            &config_path,
            r#"
                [hotkey]
                key = "F12"

                [audio]
                device = "default"
                sample_rate = 16000
                max_duration_secs = 30

                [whisper]
                model = "tiny.en"
                language = "en"

                [output]
                mode = "clipboard"
            "#,
        )
        .unwrap();

        let config = load_config(Some(&config_path)).unwrap();
        assert_eq!(config.hotkey.key, "F12");
        assert_eq!(config.whisper.model, "tiny.en");
        assert_eq!(config.output.mode, OutputMode::Clipboard);
    }

    /// Helper binaries load the same config with none of the engine
    /// features: the release voxtype-osd-quickshell is built with only
    /// `osd-gtk4` and logs into the daemon's journal, because the daemon
    /// spawns it. A capability check here therefore reported the
    /// launcher's build, not the engine's, and told an ONNX user that
    /// punctuation casing was missing while it ran. The engine-aware check
    /// lives in `TextProcessor`, which only the transcribing binary builds.
    #[test]
    fn load_config_does_not_judge_punctuation_casing_by_the_loading_binary() {
        use std::sync::{Arc, Mutex};

        #[derive(Clone, Default)]
        struct Capture(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Capture {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.toml");
        std::fs::write(
            &config_path,
            "engine = \"paraformer\"\n\n[text]\npunctuation_casing = true\n",
        )
        .unwrap();

        let capture = Capture::default();
        let writer = capture.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || writer.clone())
            .with_max_level(tracing::Level::WARN)
            .with_ansi(false)
            .finish();
        let config = tracing::subscriber::with_default(subscriber, || {
            load_config(Some(&config_path)).unwrap()
        });
        assert!(config.text.punctuation_casing);

        let logged = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
        assert!(
            !logged.contains("punctuation"),
            "config loading must not report punctuation-casing capability: {logged}"
        );
    }

    /// #646's user-facing contract: a config file with one broken section
    /// still loads. Before the salvage path, `load_config` returned Err here
    /// and the daemon refused to start, costing the user every setting they
    /// had over one bad value.
    #[test]
    fn load_config_warns_but_succeeds_on_a_partially_bad_file() {
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.toml");
        std::fs::write(
            &config_path,
            r#"
                [hotkey]
                key = "F13"

                [audio]
                max_duration_secs = "not a number"
            "#,
        )
        .unwrap();

        let config = load_config(Some(&config_path))
            .expect("a partially bad config must load, not refuse to start (#646)");
        assert_eq!(config.hotkey.key, "F13", "the good section must survive");
        assert_eq!(
            config.audio.max_duration_secs,
            Config::default().audio.max_duration_secs,
            "the bad section falls back to its default"
        );
    }

    #[test]
    fn load_config_tracks_explicit_zero_pre_type_delay_for_paste_mode() {
        let dir = tempfile::tempdir().unwrap();
        let omitted_path = dir.path().join("omitted.toml");
        std::fs::write(&omitted_path, "[output]\nmode = \"paste\"\n").unwrap();
        let omitted = load_config(Some(&omitted_path)).unwrap();
        assert!(!omitted.output.pre_type_delay_ms_explicit);
        assert_eq!(omitted.output.effective_paste_delay_ms(), 20);

        let explicit_path = dir.path().join("explicit-zero.toml");
        std::fs::write(
            &explicit_path,
            "[output]\nmode = \"paste\"\npre_type_delay_ms = 0\n",
        )
        .unwrap();
        let explicit = load_config(Some(&explicit_path)).unwrap();
        assert!(explicit.output.pre_type_delay_ms_explicit);
        assert_eq!(explicit.output.effective_paste_delay_ms(), 0);

    }

    #[test]
    fn whisper_mode_env_parses_case_insensitively() {
        assert_eq!(
            parse_whisper_mode_env("CTRANSLATE2"),
            Some(WhisperMode::Ctranslate2)
        );
        assert_eq!(parse_whisper_mode_env(" Local "), Some(WhisperMode::Local));
        assert_eq!(parse_whisper_mode_env("invalid"), None);
    }
}
