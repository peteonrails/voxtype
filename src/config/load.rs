use super::parse::parse_config_salvaging;
use super::{Config, GgufConfig, OpenVinoConfig, SonioxConfig, StreamingRecoveryConfig};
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
/// owns its variables; the order here only matters for the engine and its
/// language, which come before the engine-specific sections.
fn apply_env_overrides(config: &mut Config, env: &Env) {
    config.tray.apply_env(env);
    config.omarchy.apply_env(env);
    StreamingRecoveryConfig::apply_env(&mut config.streaming_recovery, env);
    config.history.apply_env(env);
    config.hotkey.apply_env(env);
    config.whisper.apply_env(env);
    config.apply_engine_env(env);
    GgufConfig::apply_env(&mut config.gguf, env);
    OpenVinoConfig::apply_env(&mut config.openvino, env);
    config.audio.apply_env(env);
    config.output.apply_env(env);
    config.text.apply_env(env);
    config.meeting.apply_env(env);
    SonioxConfig::apply_env(&mut config.soniox, env);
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

    apply_env_overrides(&mut config, &Env::new(&|name| std::env::var_os(name)));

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
    use super::super::OutputMode;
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
        use super::super::{LanguageConfig, OutputDriver, TranscriptionEngine};
        use Case::{Flag, Value};
        vec![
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
            Value("VOXTYPE_HOTKEY", "F13", |c| c.hotkey.key == "F13"),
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
            Value("VOXTYPE_GGUF_MODEL", "custom.gguf", |c| {
                c.gguf.as_ref().unwrap().model == "custom.gguf"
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
            Value("VOXTYPE_WHISPER_API_KEY", "sk-test", |c| {
                c.whisper.remote_api_key.as_deref() == Some("sk-test")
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
                c.output.pre_type_delay_ms == 77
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
            Flag("VOXTYPE_SPOKEN_PUNCTUATION", |c| c.text.spoken_punctuation),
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
            Flag("VOXTYPE_MEETING_ANNOUNCE_RECORDING", |c| {
                c.meeting.announce_recording
            }),
            Value("VOXTYPE_MEETING_ANNOUNCEMENT_VOICE", " Alba ", |c| {
                c.meeting.announcement_voice == "alba"
            }),
            Value("VOXTYPE_MEETING_ANNOUNCEMENT_VOLUME", "0.5", |c| {
                c.meeting.announcement_volume == 0.5
            }),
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
            include_str!("streaming.rs"),
            include_str!("history.rs"),
            include_str!("hotkey.rs"),
            include_str!("whisper.rs"),
            include_str!("engines/gguf.rs"),
            include_str!("engines/openvino.rs"),
            include_str!("engines/soniox.rs"),
            include_str!("audio.rs"),
            include_str!("output.rs"),
            include_str!("text.rs"),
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
        assert!(config.gguf.is_none());
        assert!(config.openvino.is_none());
        assert!(config.soniox.is_none());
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
}
