use super::parse::parse_config_salvaging;
use super::{
    AssemblyAiConfig, Config, DeepgramConfig, ElevenLabsCommitStrategy, ElevenLabsConfig,
    ElevenLabsMode, ElevenLabsRegion, OpenVinoConfig, OutputMode, RemoteAudioFormat, SonioxConfig,
    TranscriptionEngine, VoxtypeCloudConfig, XaiConfig,
};
use crate::error::VoxtypeError;
use std::path::{Path, PathBuf};

/// `VOXTYPE_DRIVER_ORDER`, comma-separated like `--driver`.
fn parse_driver_order_env(value: &str) -> Result<Vec<super::OutputDriver>, String> {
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
fn parse_bool_env(val: &str) -> bool {
    val == "1" || val.eq_ignore_ascii_case("true")
}

fn parse_remote_audio_format_env(value: &str) -> Option<RemoteAudioFormat> {
    match value.trim().to_ascii_lowercase().as_str() {
        "wav" => Some(RemoteAudioFormat::Wav),
        "opus" => Some(RemoteAudioFormat::Opus),
        _ => None,
    }
}

fn parse_remote_opus_bitrate_env(value: &str) -> Option<u32> {
    value
        .trim()
        .parse::<u32>()
        .ok()
        .map(|kbps| kbps.clamp(6, 300))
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

/// `VOXTYPE_DICTATION_SOURCE`, `VOXTYPE_LOCAL_ENGINE` and
/// `VOXTYPE_CLOUD_ENGINE`. A value that does not fit is warned about and
/// ignored, like the other environment variables.
fn apply_dictation_env(config: &mut Config) {
    use super::DictationSource;
    for (var, source) in [
        ("VOXTYPE_LOCAL_ENGINE", DictationSource::Local),
        ("VOXTYPE_CLOUD_ENGINE", DictationSource::Cloud),
    ] {
        if let Ok(name) = std::env::var(var) {
            if let Err(why) = config.set_setup_engine(source, &name) {
                tracing::warn!("{var} is ignored: {why}");
            }
        }
    }
    if let Ok(value) = std::env::var("VOXTYPE_DICTATION_SOURCE") {
        match value.parse::<DictationSource>() {
            Ok(source) => config.set_dictation_source(source),
            Err(_) => tracing::warn!(
                "VOXTYPE_DICTATION_SOURCE is ignored: '{value}' is not local or cloud"
            ),
        }
    }
}

/// `VOXTYPE_CLOUD_ENDPOINT`, `VOXTYPE_CLOUD_MODEL` and
/// `VOXTYPE_CLOUD_LANGUAGE` over `[voxtype-cloud]`. The license key has its
/// own lookup (`VOXTYPE_CLOUD_LICENSE_KEY`) in the credentials module.
fn apply_voxtype_cloud_env(config: &mut Config, var: impl Fn(&str) -> Option<String>) {
    let endpoint = var("VOXTYPE_CLOUD_ENDPOINT");
    let model = var("VOXTYPE_CLOUD_MODEL");
    let language = var("VOXTYPE_CLOUD_LANGUAGE");
    let timeout = var("VOXTYPE_CLOUD_TIMEOUT_SECS").and_then(|v| match v.trim().parse::<u64>() {
        Ok(secs) => Some(secs),
        Err(_) => {
            tracing::warn!("Ignoring VOXTYPE_CLOUD_TIMEOUT_SECS={v}: not a number of seconds");
            None
        }
    });
    if endpoint.is_none() && model.is_none() && language.is_none() && timeout.is_none() {
        return;
    }
    let cloud = config
        .voxtype_cloud
        .get_or_insert_with(VoxtypeCloudConfig::default);
    if let Some(endpoint) = endpoint {
        cloud.endpoint = Some(endpoint).filter(|e| !e.trim().is_empty());
    }
    if let Some(model) = model.filter(|m| !m.trim().is_empty()) {
        cloud.model = model.trim().to_string();
    }
    if let Some(language) = language {
        cloud.language = Some(language).filter(|l| !l.trim().is_empty());
    }
    if let Some(secs) = timeout {
        cloud.timeout_secs = Some(secs);
    }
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
    apply_dictation_env(&mut config);

    if let Ok(value) = std::env::var("VOXTYPE_TRAY_ENABLED") {
        config.tray.enabled = parse_bool_env(&value);
    }
    if let Ok(value) = std::env::var("VOXTYPE_OMARCHY_LINK_SETTINGS_PLUGIN") {
        config.omarchy.link_settings_plugin = parse_bool_env(&value);
    }
    if let Ok(value) = std::env::var("VOXTYPE_STREAMING_RECOVERY") {
        config
            .streaming_recovery
            .get_or_insert_with(Default::default)
            .enabled = parse_bool_env(&value);
    }
    if let Ok(value) = std::env::var("VOXTYPE_STREAMING_STOP_TIMEOUT_SECS") {
        if let Ok(timeout_secs) = value.parse::<u64>() {
            // Same range as --streaming-stop-timeout-secs and `config set`.
            config
                .streaming_recovery
                .get_or_insert_with(Default::default)
                .stop_timeout_secs = timeout_secs.clamp(1, 120);
        }
    }
    if let Ok(value) = std::env::var("VOXTYPE_STREAMING_COMMIT") {
        match super::StreamingCommit::parse(&value) {
            Some(commit) => config.output.streaming_commit = commit,
            None => tracing::warn!(
                "Ignoring VOXTYPE_STREAMING_COMMIT={value:?}: expected \"live\" or \"on_stop\""
            ),
        }
    }
    if let Ok(path) = std::env::var("VOXTYPE_STREAMING_PREVIEW_FILE") {
        config.output.streaming_preview_file = Some(path);
    }
    if let Ok(value) = std::env::var("VOXTYPE_STREAMING_FINAL_PASS") {
        config.output.streaming_final_pass = parse_bool_env(&value);
    }

    // Dictation history
    if let Ok(value) = std::env::var("VOXTYPE_HISTORY_ENABLED") {
        config.history.enabled = parse_bool_env(&value);
    }
    if let Ok(value) = std::env::var("VOXTYPE_HISTORY_PAUSED") {
        config.history.paused = parse_bool_env(&value);
    }
    if let Ok(value) = std::env::var("VOXTYPE_HISTORY_RETENTION_DAYS") {
        match value.trim().parse() {
            Ok(days) => config.history.retention_days = days,
            Err(_) => tracing::warn!(
                "VOXTYPE_HISTORY_RETENTION_DAYS must be a whole number of days, ignoring {:?}",
                value
            ),
        }
    }
    if let Ok(value) = std::env::var("VOXTYPE_HISTORY_EXCLUDE_APPS") {
        config.history.exclude_apps = super::parse_history_app_list(&value);
    }
    if let Ok(value) = std::env::var("VOXTYPE_HISTORY_RECORD_APP") {
        config.history.record_app = parse_bool_env(&value);
    }
    if let Ok(value) = std::env::var("VOXTYPE_HISTORY_RECORD_WINDOW_TITLE") {
        config.history.record_window_title = parse_bool_env(&value);
    }

    // Local speech-to-text API
    if let Ok(value) = std::env::var("VOXTYPE_API_ENABLED") {
        config.api.enabled = parse_bool_env(&value);
    }
    if let Ok(value) = std::env::var("VOXTYPE_API_HOST") {
        config.api.host = value.trim().to_string();
    }
    env_number("VOXTYPE_API_PORT", &mut config.api.port);
    env_number("VOXTYPE_API_MAX_UPLOAD_MB", &mut config.api.max_upload_mb);
    env_number("VOXTYPE_API_MAX_AUDIO_SECS", &mut config.api.max_audio_secs);
    if let Ok(value) = std::env::var("VOXTYPE_API_KEY_FILE") {
        config.api.api_key_file = Some(value.trim().to_string()).filter(|v| !v.is_empty());
    }
    env_number(
        "VOXTYPE_API_MAX_QUEUED_REQUESTS",
        &mut config.api.max_queued_requests,
    );

    // Override from environment variables
    // Hotkey
    if let Ok(key) = std::env::var("VOXTYPE_HOTKEY") {
        config.hotkey.key = key;
    }
    if let Ok(val) = std::env::var("VOXTYPE_HOTKEY_ENABLED") {
        config.hotkey.enabled = parse_bool_env(&val);
    }
    if let Ok(key) = std::env::var("VOXTYPE_CANCEL_KEY") {
        config.hotkey.cancel_key = Some(key);
    }
    if let Ok(key) = std::env::var("VOXTYPE_PASTE_LAST_KEY") {
        config.hotkey.paste_last_key = Some(key);
    }

    // Whisper / engine
    if let Ok(model) = std::env::var("VOXTYPE_MODEL") {
        config.whisper.model = model;
    }
    if let Ok(engine) = std::env::var("VOXTYPE_ENGINE") {
        match engine.parse::<TranscriptionEngine>() {
            Ok(e) => config.select_engine(e),
            Err(_) => tracing::warn!("Unknown VOXTYPE_ENGINE value: {}", engine),
        }
    }
    // The active engine's language, before the engine-specific variables
    // below so `VOXTYPE_GGUF_LANGUAGE` still wins for GGUF (#860).
    if let Ok(lang) = std::env::var("VOXTYPE_LANGUAGE") {
        config.apply_language_override(&lang, "VOXTYPE_LANGUAGE");
    }
    if let Ok(model) = std::env::var("VOXTYPE_GGUF_MODEL") {
        config.gguf.get_or_insert_with(Default::default).model = model;
    }
    if let Ok(architecture) = std::env::var("VOXTYPE_GGUF_ARCHITECTURE") {
        config
            .gguf
            .get_or_insert_with(Default::default)
            .architecture = architecture;
    }
    if let Ok(language) = std::env::var("VOXTYPE_GGUF_LANGUAGE") {
        config.gguf.get_or_insert_with(Default::default).language = language;
    }
    if let Ok(backend) = std::env::var("VOXTYPE_GGUF_BACKEND") {
        config
            .gguf
            .get_or_insert_with(Default::default)
            .gguf_backend = backend;
    }
    if let Ok(value) = std::env::var("VOXTYPE_GGUF_THREADS") {
        if let Ok(threads) = value.parse::<usize>() {
            config.gguf.get_or_insert_with(Default::default).threads = Some(threads);
        }
    }
    if let Ok(value) = std::env::var("VOXTYPE_GGUF_ON_DEMAND_LOADING") {
        config
            .gguf
            .get_or_insert_with(Default::default)
            .on_demand_loading = parse_bool_env(&value);
    }
    if let Ok(value) = std::env::var("VOXTYPE_GGUF_STREAMING") {
        config.gguf.get_or_insert_with(Default::default).streaming = parse_bool_env(&value);
    }
    if let Ok(val) = std::env::var("VOXTYPE_TRANSLATE") {
        config.whisper.translate = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var("VOXTYPE_THREADS") {
        if let Ok(n) = val.parse::<usize>() {
            config.whisper.threads = Some(n);
        }
    }
    if let Ok(val) = std::env::var("VOXTYPE_GPU_ISOLATION") {
        config.whisper.gpu_isolation = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var("VOXTYPE_GPU_DEVICE") {
        if let Ok(n) = val.parse::<i32>() {
            config.whisper.gpu_device = Some(n);
        }
    }
    if let Ok(val) = std::env::var("VOXTYPE_GPU_REQUIRED") {
        config.whisper.gpu_required = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var("VOXTYPE_FLASH_ATTENTION") {
        config.whisper.flash_attention = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var("VOXTYPE_ON_DEMAND_LOADING") {
        config.whisper.on_demand_loading = parse_bool_env(&val);
    }
    if let Ok(dir) = std::env::var("VOXTYPE_OPENVINO_DIR") {
        config
            .openvino
            .get_or_insert_with(OpenVinoConfig::default)
            .openvino_dir = Some(dir);
    }

    // Audio
    if let Ok(device) = std::env::var("VOXTYPE_AUDIO_DEVICE") {
        config.audio.device = device;
    }
    if let Ok(val) = std::env::var("VOXTYPE_MAX_DURATION_SECS") {
        if let Ok(n) = val.parse::<u32>() {
            config.audio.max_duration_secs = n;
        }
    }
    if let Ok(val) = std::env::var("VOXTYPE_AUDIO_FEEDBACK") {
        config.audio.feedback.enabled = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var("VOXTYPE_KEEP_FAILED_RECORDINGS") {
        config.audio.keep_failed_recordings = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var("VOXTYPE_PAUSE_MEDIA") {
        config.audio.pause_media = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var("VOXTYPE_DUCK_MEDIA") {
        config.audio.duck_media = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var("VOXTYPE_DUCK_MEDIA_VOLUME_PERCENT") {
        if let Ok(n) = val.parse::<u8>() {
            config.audio.duck_media_volume_percent = n.min(150);
        }
    }
    if let Ok(val) = std::env::var("VOXTYPE_DUCK_MEDIA_FADE_MS") {
        if let Ok(n) = val.parse::<u32>() {
            config.audio.duck_media_fade_ms = n;
        }
    }
    if let Ok(val) = std::env::var("VOXTYPE_DEAD_INPUT_DETECTION") {
        config.audio.dead_input.enabled = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var("VOXTYPE_DEAD_INPUT_WINDOW_MS") {
        if let Ok(window_ms) = val.parse::<u32>() {
            config.audio.dead_input.window_ms = window_ms;
        }
    }
    if let Ok(val) = std::env::var("VOXTYPE_DEAD_INPUT_THRESHOLD_DBFS") {
        if let Ok(threshold) = val.parse::<f32>() {
            config.audio.dead_input.threshold_dbfs = threshold;
        }
    }
    if let Ok(val) = std::env::var("VOXTYPE_WAIT_FOR_DEVICE") {
        config.audio.wait_for_device = parse_bool_env(&val);
    }

    // Output
    if let Ok(mode) = std::env::var("VOXTYPE_OUTPUT_MODE") {
        config.output.mode = match mode.to_lowercase().as_str() {
            "clipboard" => OutputMode::Clipboard,
            "paste" => OutputMode::Paste,
            "file" => OutputMode::File,
            _ => OutputMode::Type,
        };
    }
    if let Ok(append_text) = std::env::var("VOXTYPE_APPEND_TEXT") {
        config.output.append_text = Some(append_text);
    }
    if std::env::var("VOXTYPE_WTYPE_SHIFT_PREFIX")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
    {
        config.output.wtype_shift_prefix = true;
    }
    if let Ok(val) = std::env::var("VOXTYPE_AUTO_SUBMIT") {
        config.output.auto_submit = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var("VOXTYPE_SHIFT_ENTER_NEWLINES") {
        config.output.shift_enter_newlines = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var("VOXTYPE_PRE_TYPE_DELAY") {
        if let Ok(n) = val.parse::<u32>() {
            config.output.pre_type_delay_ms = n;
            config.output.pre_type_delay_ms_explicit = true;
        }
    }
    if let Ok(val) = std::env::var("VOXTYPE_TYPE_DELAY") {
        if let Ok(n) = val.parse::<u32>() {
            config.output.type_delay_ms = n;
        }
    }
    if let Ok(val) = std::env::var("VOXTYPE_FALLBACK_TO_CLIPBOARD") {
        config.output.fallback_to_clipboard = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var("VOXTYPE_KEEP_UNDELIVERED_TEXT") {
        config.output.keep_undelivered_text = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var("VOXTYPE_SPOKEN_PUNCTUATION") {
        config.text.spoken_punctuation = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var("VOXTYPE_MEETING_ANNOUNCE_RECORDING") {
        config.meeting.announce_recording = parse_bool_env(&val);
    }
    if let Ok(voice) = std::env::var("VOXTYPE_MEETING_ANNOUNCEMENT_VOICE") {
        config.meeting.announcement_voice = voice.trim().to_lowercase();
    }
    if let Ok(val) = std::env::var("VOXTYPE_MEETING_ANNOUNCEMENT_VOLUME") {
        match crate::meeting::announce::parse_volume(&val) {
            Ok(volume) => config.meeting.announcement_volume = volume,
            Err(e) => tracing::warn!("Ignoring VOXTYPE_MEETING_ANNOUNCEMENT_VOLUME: {}", e),
        }
    }
    if let Ok(val) = std::env::var("VOXTYPE_MEETING_SPEAKER_NAMES") {
        let mode = val.trim().to_lowercase();
        if crate::meeting::speaker_names::MODES.contains(&mode.as_str()) {
            config.meeting.speaker_names = mode;
        } else {
            tracing::warn!(
                "Ignoring VOXTYPE_MEETING_SPEAKER_NAMES={:?}: use auto or off",
                val
            );
        }
    }
    if let Ok(path) = std::env::var("VOXTYPE_MEETING_SPEAKER_EVENTS") {
        config.meeting.speaker_events_path = path.trim().to_string();
    }
    if let Ok(path) = std::env::var("VOXTYPE_MEETING_ANNOUNCEMENT_FILE") {
        config.meeting.announcement_file = Some(path).filter(|p| !p.trim().is_empty());
    }
    if let Ok(val) = std::env::var("VOXTYPE_LARD_DISFLUENCY") {
        config.text.lard_disfluency = parse_bool_env(&val);
    }
    if let Some(path) = std::env::var_os("VOXTYPE_LARD_MODEL_PATH") {
        config.text.lard_model_path = Some(path.into());
    }
    if let Ok(language) = std::env::var("VOXTYPE_TEXT_LANGUAGE") {
        if let Err(message) = config.text.set_language(&language) {
            tracing::warn!("VOXTYPE_TEXT_LANGUAGE is ignored: {message}");
        }
    }
    if let Ok(val) = std::env::var("VOXTYPE_PUNCTUATION_CASING") {
        config.text.punctuation_casing = parse_bool_env(&val);
    }
    if let Ok(value) = std::env::var("VOXTYPE_DRIVER_ORDER") {
        match parse_driver_order_env(&value) {
            Ok(order) => config.output.driver_order = Some(order),
            Err(e) => tracing::warn!("VOXTYPE_DRIVER_ORDER is ignored: {}", e),
        }
    }
    if let Ok(keys) = std::env::var("VOXTYPE_PASTE_KEYS") {
        config.output.paste_keys = Some(keys);
    }
    if let Ok(keys) = std::env::var("VOXTYPE_PASTE_KEYS_TERMINAL") {
        config.output.paste_keys_terminal = Some(keys);
    }
    if let Ok(layout) = std::env::var("VOXTYPE_DOTOOL_XKB_LAYOUT") {
        config.output.dotool_xkb_layout = Some(layout);
    }
    if let Ok(variant) = std::env::var("VOXTYPE_DOTOOL_XKB_VARIANT") {
        config.output.dotool_xkb_variant = Some(variant);
    }
    if let Ok(layout) = std::env::var("VOXTYPE_UINPUT_XKB_LAYOUT") {
        config.output.uinput_xkb_layout = Some(layout);
    }
    if let Ok(variant) = std::env::var("VOXTYPE_UINPUT_XKB_VARIANT") {
        config.output.uinput_xkb_variant = Some(variant);
    }
    if let Ok(command) = std::env::var("VOXTYPE_UINPUT_READY_COMMAND") {
        config.output.uinput_ready_command = Some(command);
    }
    if let Ok(layout) = std::env::var("VOXTYPE_EITYPE_XKB_LAYOUT") {
        config.output.eitype_xkb_layout = Some(layout);
    }
    if let Ok(variant) = std::env::var("VOXTYPE_EITYPE_XKB_VARIANT") {
        config.output.eitype_xkb_variant = Some(variant);
    }

    // Remote whisper
    if let Ok(endpoint) = std::env::var("VOXTYPE_REMOTE_ENDPOINT") {
        config.whisper.remote_endpoint = Some(endpoint);
    }
    if let Ok(path) = std::env::var("VOXTYPE_REMOTE_PATH") {
        config.whisper.remote_path = Some(path);
    }
    if let Ok(provider) = std::env::var("VOXTYPE_REMOTE_PROVIDER") {
        config.whisper.remote_provider = Some(provider);
    }
    if let Ok(file) = std::env::var("VOXTYPE_REMOTE_API_KEY_FILE") {
        config.whisper.remote_api_key_file = Some(file);
    }
    if let Ok(model) = std::env::var("VOXTYPE_REMOTE_MODEL") {
        config.whisper.remote_model = Some(model);
    }
    if let Ok(val) = std::env::var("VOXTYPE_REMOTE_TIMEOUT_SECS") {
        match val.trim().parse::<u64>() {
            Ok(secs) => config.whisper.remote_timeout_secs = Some(secs),
            Err(_) => tracing::warn!(
                "VOXTYPE_REMOTE_TIMEOUT_SECS is ignored: {:?} is not a whole number of seconds",
                val
            ),
        }
    }
    if let Ok(val) = std::env::var("VOXTYPE_REMOTE_FALLBACK") {
        config.whisper.remote_fallback = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var("VOXTYPE_REMOTE_SEND_AUTO_LANGUAGE") {
        config.whisper.remote_send_auto_language = parse_bool_env(&val);
    }
    if let Ok(key) = std::env::var("VOXTYPE_WHISPER_API_KEY") {
        config.whisper.remote_api_key = Some(key);
    }
    if let Ok(format) = std::env::var("VOXTYPE_REMOTE_AUDIO_FORMAT") {
        match parse_remote_audio_format_env(&format) {
            Some(format) => config.whisper.remote_audio_format = format,
            None => tracing::warn!(
                "VOXTYPE_REMOTE_AUDIO_FORMAT must be wav or opus, ignoring {:?}",
                format
            ),
        }
    }
    if let Ok(bitrate) = std::env::var("VOXTYPE_REMOTE_OPUS_BITRATE_KBPS") {
        match parse_remote_opus_bitrate_env(&bitrate) {
            Some(kbps) => config.whisper.remote_opus_bitrate_kbps = kbps,
            None => tracing::warn!(
                "VOXTYPE_REMOTE_OPUS_BITRATE_KBPS must be a whole number from 6 to 300, ignoring {:?}",
                bitrate
            ),
        }
    }

    // Soniox
    if let Ok(key) = std::env::var("SONIOX_API_KEY") {
        config
            .soniox
            .get_or_insert_with(SonioxConfig::default)
            .api_key = Some(key);
    }
    if let Ok(region) = std::env::var("VOXTYPE_SONIOX_REGION") {
        config
            .soniox
            .get_or_insert_with(SonioxConfig::default)
            .region = region;
    }

    // Deepgram. The key itself is read from the environment by the engine;
    // only the file that holds it is a setting.
    if let Ok(path) = std::env::var("VOXTYPE_DEEPGRAM_API_KEY_FILE") {
        config
            .deepgram
            .get_or_insert_with(DeepgramConfig::default)
            .api_key_file = Some(path);
    }
    // xAI. The key itself is read from the environment by the engine; only
    // the file that holds it is a setting.
    if let Ok(path) = std::env::var("VOXTYPE_XAI_API_KEY_FILE") {
        config
            .xai
            .get_or_insert_with(XaiConfig::default)
            .api_key_file = Some(path);
    }
    if let Ok(endpoint) = std::env::var("VOXTYPE_XAI_ENDPOINT") {
        config.xai.get_or_insert_with(XaiConfig::default).endpoint = Some(endpoint);
    }
    if let Ok(val) = std::env::var("VOXTYPE_XAI_FORMAT") {
        config.xai.get_or_insert_with(XaiConfig::default).format = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var("VOXTYPE_XAI_TIMEOUT_SECS") {
        if let Ok(secs) = val.parse::<u64>() {
            config
                .xai
                .get_or_insert_with(XaiConfig::default)
                .timeout_secs = Some(secs);
        } else {
            tracing::warn!("Invalid VOXTYPE_XAI_TIMEOUT_SECS value: {}", val);
        }
    }
    // AssemblyAI. The key itself is read from the environment by the
    // engine; only the file that holds it is a setting.
    if let Ok(path) = std::env::var("VOXTYPE_ASSEMBLYAI_API_KEY_FILE") {
        config
            .assemblyai
            .get_or_insert_with(AssemblyAiConfig::default)
            .api_key_file = Some(path);
    }
    if let Ok(val) = std::env::var("VOXTYPE_ASSEMBLYAI_CLEANUP") {
        config
            .assemblyai
            .get_or_insert_with(AssemblyAiConfig::default)
            .cleanup = parse_bool_env(&val);
    }
    if let Ok(endpoint) = std::env::var("VOXTYPE_ASSEMBLYAI_ENDPOINT") {
        config
            .assemblyai
            .get_or_insert_with(AssemblyAiConfig::default)
            .endpoint = endpoint;
    }
    if let Ok(val) = std::env::var("VOXTYPE_ASSEMBLYAI_TIMEOUT_SECS") {
        if let Ok(secs) = val.parse::<u64>() {
            config
                .assemblyai
                .get_or_insert_with(AssemblyAiConfig::default)
                .timeout_secs = secs;
        } else {
            tracing::warn!("Invalid VOXTYPE_ASSEMBLYAI_TIMEOUT_SECS value: {}", val);
        }
    }
    if let Ok(prompt) = std::env::var("VOXTYPE_ASSEMBLYAI_STT_PROMPT") {
        config
            .assemblyai
            .get_or_insert_with(AssemblyAiConfig::default)
            .stt_prompt = Some(prompt);
    }
    if let Ok(instruction) = std::env::var("VOXTYPE_ASSEMBLYAI_LLM_INSTRUCTION") {
        config
            .assemblyai
            .get_or_insert_with(AssemblyAiConfig::default)
            .llm_instruction = Some(instruction);
    }
    if let Ok(mode) = std::env::var("VOXTYPE_ASSEMBLYAI_REWRITE_MODE") {
        config
            .assemblyai
            .get_or_insert_with(AssemblyAiConfig::default)
            .rewrite_mode = Some(mode);
    }
    // ElevenLabs. The key itself is read from the environment by the
    // engine; only the file that holds it is a setting. Any of these
    // materializes the section, which otherwise runs on its defaults.
    const ELEVENLABS_ENV_VARS: [&str; 9] = [
        "VOXTYPE_ELEVENLABS_API_KEY_FILE",
        "VOXTYPE_ELEVENLABS_REGION",
        "VOXTYPE_ELEVENLABS_LANGUAGE",
        "VOXTYPE_ELEVENLABS_MODE",
        "VOXTYPE_ELEVENLABS_MODEL",
        "VOXTYPE_ELEVENLABS_REALTIME_MODEL",
        "VOXTYPE_ELEVENLABS_COMMIT_STRATEGY",
        "VOXTYPE_ELEVENLABS_NO_VERBATIM",
        "VOXTYPE_ELEVENLABS_VAD_SILENCE_THRESHOLD_SECS",
    ];
    if ELEVENLABS_ENV_VARS
        .iter()
        .any(|name| std::env::var_os(name).is_some())
    {
        let elevenlabs = config
            .elevenlabs
            .get_or_insert_with(ElevenLabsConfig::default);
        if let Ok(path) = std::env::var("VOXTYPE_ELEVENLABS_API_KEY_FILE") {
            elevenlabs.api_key_file = Some(path);
        }
        if let Ok(region) = std::env::var("VOXTYPE_ELEVENLABS_REGION") {
            match region.parse::<ElevenLabsRegion>() {
                Ok(region) => elevenlabs.region = region,
                Err(_) => tracing::warn!("Unknown VOXTYPE_ELEVENLABS_REGION value: {}", region),
            }
        }
        if let Ok(language) = std::env::var("VOXTYPE_ELEVENLABS_LANGUAGE") {
            elevenlabs.set_language_code(&language);
        }
        if let Ok(mode) = std::env::var("VOXTYPE_ELEVENLABS_MODE") {
            match mode.parse::<ElevenLabsMode>() {
                Ok(mode) => elevenlabs.mode = mode,
                Err(_) => tracing::warn!("Unknown VOXTYPE_ELEVENLABS_MODE value: {}", mode),
            }
        }
        if let Ok(model) = std::env::var("VOXTYPE_ELEVENLABS_MODEL") {
            elevenlabs.model = model;
        }
        if let Ok(model) = std::env::var("VOXTYPE_ELEVENLABS_REALTIME_MODEL") {
            elevenlabs.realtime_model = model;
        }
        if let Ok(strategy) = std::env::var("VOXTYPE_ELEVENLABS_COMMIT_STRATEGY") {
            match strategy.parse::<ElevenLabsCommitStrategy>() {
                Ok(strategy) => elevenlabs.commit_strategy = strategy,
                Err(_) => tracing::warn!(
                    "Unknown VOXTYPE_ELEVENLABS_COMMIT_STRATEGY value: {}",
                    strategy
                ),
            }
        }
        if let Ok(value) = std::env::var("VOXTYPE_ELEVENLABS_NO_VERBATIM") {
            elevenlabs.no_verbatim = parse_bool_env(&value);
        }
        if let Ok(value) = std::env::var("VOXTYPE_ELEVENLABS_VAD_SILENCE_THRESHOLD_SECS") {
            match value.parse::<f32>() {
                Ok(value) => {
                    if let Err(error) = elevenlabs.set_vad_silence_threshold_secs(value) {
                        tracing::warn!("{error}");
                    }
                }
                Err(_) => tracing::warn!(
                    "Invalid VOXTYPE_ELEVENLABS_VAD_SILENCE_THRESHOLD_SECS value: {}",
                    value
                ),
            }
        }
    }
    apply_voxtype_cloud_env(&mut config, |var| std::env::var(var).ok());
    if let Ok(val) = std::env::var("VOXTYPE_RESTORE_CLIPBOARD") {
        config.output.restore_clipboard = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var("VOXTYPE_RESTORE_CLIPBOARD_DELAY_MS") {
        if let Ok(ms) = val.parse::<u32>() {
            config.output.restore_clipboard_delay_ms = ms;
        }
    }
    if let Ok(val) = std::env::var("VOXTYPE_SMART_AUTO_SUBMIT") {
        config.text.smart_auto_submit = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var("VOXTYPE_FILTER_FILLERS") {
        config.text.filter_filler_words = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var("VOXTYPE_STRIP_MODEL_PUNCTUATION") {
        config.text.strip_model_punctuation = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var("VOXTYPE_COLLAPSE_RESTARTS") {
        config.text.collapse_restarts = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var("VOXTYPE_REPAIR_SENTENCE_BREAKS") {
        config.text.repair_sentence_breaks = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var("VOXTYPE_FORMAT_NUMBERS") {
        config.text.format_numbers = parse_bool_env(&val);
    }
    if let Ok(val) = std::env::var(super::VOXTYPE_CLOUD_ALLOW_CUSTOM_ENDPOINT_ENV) {
        config
            .voxtype_cloud
            .get_or_insert_with(Default::default)
            .allow_custom_endpoint = parse_bool_env(&val);
    }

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

/// Set `target` from a numeric environment variable, warning and keeping the
/// current value when it does not parse.
fn env_number<T: std::str::FromStr>(name: &str, target: &mut T) {
    if let Ok(value) = std::env::var(name) {
        match value.trim().parse() {
            Ok(parsed) => *target = parsed,
            Err(_) => tracing::warn!("{} must be a whole number, ignoring {:?}", name, value),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voxtype_cloud_env_overrides_the_config_section() {
        let mut config = Config::default();
        apply_voxtype_cloud_env(&mut config, |_| None);
        assert!(
            config.voxtype_cloud.is_none(),
            "no variable leaves the section unset"
        );

        let vars = |var: &str| match var {
            "VOXTYPE_CLOUD_ENDPOINT" => Some("https://api-staging.voxtype.io".to_string()),
            "VOXTYPE_CLOUD_MODEL" => Some("gigaam-v4".to_string()),
            _ => None,
        };
        apply_voxtype_cloud_env(&mut config, vars);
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
        apply_voxtype_cloud_env(&mut config, |var| match var {
            "VOXTYPE_CLOUD_MODEL" | "VOXTYPE_CLOUD_ENDPOINT" => Some(" ".to_string()),
            _ => None,
        });
        let cloud = config.voxtype_cloud.as_ref().unwrap();
        assert_eq!(cloud.model, "gigaam-v4");
        assert_eq!(cloud.endpoint, None);
    }

    #[test]
    fn voxtype_cloud_timeout_env_overrides_the_default() {
        let mut config = Config::default();
        apply_voxtype_cloud_env(&mut config, |var| {
            (var == "VOXTYPE_CLOUD_TIMEOUT_SECS").then(|| "240".to_string())
        });
        let cloud = config.voxtype_cloud.as_ref().unwrap();
        assert_eq!(cloud.timeout(), std::time::Duration::from_secs(240));

        let mut config = Config::default();
        apply_voxtype_cloud_env(&mut config, |var| {
            (var == "VOXTYPE_CLOUD_TIMEOUT_SECS").then(|| "soon".to_string())
        });
        assert!(config.voxtype_cloud.is_none(), "a bad value is ignored");
        assert_eq!(
            crate::config::VoxtypeCloudConfig::default().timeout(),
            std::time::Duration::from_secs(180)
        );
    }

    #[test]
    fn driver_order_env_parses_like_the_cli_flag() {
        use super::super::OutputDriver;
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
}
