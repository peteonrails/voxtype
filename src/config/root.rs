use super::{
    AssemblyAiConfig, AudioConfig, CohereConfig, DeepgramConfig, DolphinConfig, EagerConfig,
    ElevenLabsConfig, EngineLanguage, EngineSection, GgufConfig, HotkeyConfig, MeetingConfig,
    MoonshineConfig, OmnilingualConfig, OpenVinoConfig, OutputConfig, ParaformerConfig,
    ParakeetConfig, Profile, SenseVoiceConfig, SonioxConfig, StatusConfig, StreamingConfig,
    StreamingRecoveryConfig, TextConfig, TinyAsrConfig, TranscriptionEngine, VadConfig,
    VocabularyConfig, VoxtypeCloudConfig, WhisperConfig, XaiConfig,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

/// The `--config` file, when one was given. See [`Config::set_path_override`].
static CONFIG_PATH_OVERRIDE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

fn default_state_file() -> Option<String> {
    Some("auto".to_string())
}

/// Where [`Config::text_language`] got its answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextLanguageSource {
    /// The active engine's own language setting.
    Engine,
    /// The selected model writes only this language.
    Model,
    /// The user's `text.language`.
    Declared,
}

/// Root configuration structure
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Config {
    #[serde(default)]
    pub hotkey: HotkeyConfig,
    #[serde(default)]
    pub audio: AudioConfig,
    #[serde(default)]
    pub whisper: WhisperConfig,
    #[serde(default)]
    pub output: OutputConfig,

    /// Transcription engine: "whisper" (default) or "parakeet"
    /// Parakeet requires: cargo build --features parakeet
    #[serde(default)]
    pub engine: TranscriptionEngine,

    /// Parakeet configuration (optional, only used when engine = "parakeet")
    #[serde(default)]
    pub parakeet: Option<ParakeetConfig>,

    /// Moonshine configuration (optional, only used when engine = "moonshine")
    #[serde(default)]
    pub moonshine: Option<MoonshineConfig>,

    /// SenseVoice configuration (optional, only used when engine = "sensevoice")
    #[serde(default)]
    pub sensevoice: Option<SenseVoiceConfig>,

    /// Paraformer configuration (optional, only used when engine = "paraformer")
    #[serde(default)]
    pub paraformer: Option<ParaformerConfig>,

    /// Dolphin configuration (optional, only used when engine = "dolphin")
    #[serde(default)]
    pub dolphin: Option<DolphinConfig>,

    /// Omnilingual configuration (optional, only used when engine = "omnilingual")
    #[serde(default)]
    pub omnilingual: Option<OmnilingualConfig>,

    /// Cohere Transcribe configuration (optional, only used when engine = "cohere")
    #[serde(default)]
    pub cohere: Option<CohereConfig>,

    /// Shared native GGUF configuration (optional, only used for engine = "gguf").
    #[serde(default)]
    pub gguf: Option<GgufConfig>,

    /// Telegram TinyASR configuration (optional, only used when engine = "tinyasr").
    #[serde(default)]
    pub tinyasr: Option<TinyAsrConfig>,

    /// OpenVINO Whisper configuration (optional, only used when engine = "openvino")
    #[serde(default)]
    pub openvino: Option<OpenVinoConfig>,

    /// Soniox cloud streaming WebSocket STT configuration
    /// (optional, only used when engine = "soniox")
    #[serde(default)]
    pub soniox: Option<SonioxConfig>,

    /// xAI Grok STT (optional, used when engine = "xai")
    #[serde(default)]
    pub xai: Option<XaiConfig>,

    /// AssemblyAI Dictation API (optional, used when engine = "assemblyai")
    #[serde(default)]
    pub assemblyai: Option<AssemblyAiConfig>,
    /// ElevenLabs Scribe cloud transcription configuration
    /// (optional, only used when engine = "elevenlabs")
    #[serde(default)]
    pub elevenlabs: Option<ElevenLabsConfig>,

    /// Voxtype Cloud configuration (optional, only used when
    /// engine = "voxtype-cloud", or by its `bridge` while a local model
    /// downloads)
    #[serde(default, rename = "voxtype-cloud")]
    pub voxtype_cloud: Option<VoxtypeCloudConfig>,

    /// Shared sliding-window streaming engine tuning, used by every batch
    /// backend wrapped in `transcribe::sliding_window` (currently `whisper`
    /// and `openvino`). `None` when config.toml has no `[streaming]`
    /// section, in which case each engine falls back to its own deprecated
    /// `streaming_*` fields — see `StreamingConfig::resolve`.
    #[serde(default)]
    pub streaming: Option<StreamingConfig>,

    /// Recovery settings for every streaming backend. Separate from
    /// `[streaming]` so changing recovery cannot override legacy tuning.
    #[serde(default)]
    pub streaming_recovery: Option<StreamingRecoveryConfig>,

    /// Shared eager chunked transcription settings, used across every batch
    /// engine (Whisper, Cohere, Parakeet, GGUF, …). `None` when config.toml
    /// has no `[eager]` section, in which case `[whisper]`'s deprecated
    /// `eager_processing` and `eager_chunk_secs` fields apply as fallbacks —
    /// see `EagerConfig::resolve`.
    #[serde(default)]
    pub eager: Option<EagerConfig>,

    /// Deepgram cloud STT configuration, streaming and batch
    /// (optional, only used when engine = "deepgram")
    #[serde(default)]
    pub deepgram: Option<DeepgramConfig>,
    /// Device, threads and GPU memory policy shared by every engine.
    /// Parsed for forward compatibility; engines still read their own
    /// per-engine settings.
    #[serde(default, skip_serializing_if = "super::InferenceConfig::is_default")]
    pub inference: super::InferenceConfig,

    /// Top-level convenience alias for `[inference] unload_after_idle_secs`
    /// (#940). Used only when `[inference]` did not explicitly set
    /// `unload_after_idle_secs`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unload_after_idle_secs: Option<u64>,

    /// Text processing configuration (replacements, spoken punctuation)
    #[serde(default)]
    pub text: TextConfig,

    /// Vocabulary for every recording, with or without a profile. A
    /// profile's own vocabulary is added after it.
    #[serde(default)]
    pub vocabulary: VocabularyConfig,

    /// Voice Activity Detection configuration
    /// When enabled, filters silence-only recordings before transcription
    #[serde(default)]
    pub vad: VadConfig,

    /// Status display configuration (icons for Waybar/tray integrations)
    #[serde(default)]
    pub status: StatusConfig,

    /// On-screen display visualizer configuration. Controls whether the
    /// daemon spawns the `voxtype-osd` child and how it renders.
    #[serde(default)]
    pub osd: crate::osd::config::OsdConfig,

    /// Native Linux StatusNotifierItem tray, enabled unless explicitly disabled.
    #[serde(default)]
    pub tray: TrayConfig,

    /// Omarchy desktop integration (the packaged Settings panel).
    #[serde(default)]
    pub omarchy: OmarchyConfig,

    /// Meeting transcription configuration
    #[serde(default)]
    pub meeting: MeetingConfig,

    /// Dictation history. Off unless enabled; new configs enable it.
    #[serde(default)]
    pub history: super::HistoryConfig,

    /// Local OpenAI-compatible speech-to-text API. Off unless enabled.
    #[serde(default)]
    pub api: super::ApiConfig,

    /// Optional path to state file for external integrations (e.g., Waybar)
    /// When set, the daemon writes current state ("idle", "recording", "transcribing")
    /// to this file whenever state changes.
    /// Example: "/run/user/1000/voxtype/state" or use "auto" for default location
    #[serde(default = "default_state_file")]
    pub state_file: Option<String>,

    /// Named profiles for context-specific settings
    /// Example: [profiles.slack], [profiles.code]
    /// Use with: `voxtype record start --profile slack`
    #[serde(default)]
    pub profiles: HashMap<String, Profile>,

    /// The local and cloud setups and the flipper between them. Absent in
    /// configs written before 1.4.0, which keep using `engine`.
    #[serde(default)]
    pub dictation: super::DictationConfig,
}

/// Tray preferences are retained on all platforms; runtime support is Linux-only.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TrayConfig {
    #[serde(default = "default_tray_enabled")]
    pub enabled: bool,
}

fn default_tray_enabled() -> bool {
    true
}

impl Default for TrayConfig {
    fn default() -> Self {
        Self {
            enabled: default_tray_enabled(),
        }
    }
}

/// Omarchy integration preferences. Ignored on desktops without Omarchy.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct OmarchyConfig {
    /// Let the daemon link the packaged Settings panel into
    /// `~/.config/omarchy/plugins` on its first start, and refresh it after a
    /// package upgrade. `voxtype setup omarchy` works either way.
    #[serde(default = "default_link_settings_plugin")]
    pub link_settings_plugin: bool,
}

fn default_link_settings_plugin() -> bool {
    true
}

impl Default for OmarchyConfig {
    fn default() -> Self {
        Self {
            link_settings_plugin: default_link_settings_plugin(),
        }
    }
}

/// What [`Config::active_gguf`] returns: the engine's config section (also
/// its `--engine` name for the worker), its model, and its `gguf_backend`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveGguf<'a> {
    pub section: &'static str,
    pub model: &'a str,
    pub backend: &'a str,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hotkey: HotkeyConfig::default(),
            audio: AudioConfig::default(),
            whisper: WhisperConfig::default(),
            output: OutputConfig::default(),
            engine: TranscriptionEngine::default(),
            parakeet: None,
            moonshine: None,
            sensevoice: None,
            paraformer: None,
            dolphin: None,
            omnilingual: None,
            cohere: None,
            gguf: None,
            tinyasr: None,
            openvino: None,
            soniox: None,
            xai: None,
            assemblyai: None,
            elevenlabs: None,
            voxtype_cloud: None,
            streaming: None,
            streaming_recovery: None,
            eager: None,
            deepgram: None,
            inference: super::InferenceConfig::default(),
            unload_after_idle_secs: None,
            text: TextConfig::default(),
            vocabulary: VocabularyConfig::default(),
            vad: VadConfig::default(),
            status: StatusConfig::default(),
            osd: crate::osd::config::OsdConfig::default(),
            tray: TrayConfig::default(),
            omarchy: OmarchyConfig::default(),
            meeting: MeetingConfig::default(),
            history: super::HistoryConfig::default(),
            api: super::ApiConfig::default(),
            state_file: default_state_file(),
            profiles: HashMap::new(),
            dictation: super::DictationConfig::default(),
        }
    }
}

impl Config {
    /// Returns true if the active engine will stream output that types at
    /// the cursor while recording.
    ///
    /// Used to decide whether to auto-promote push-to-talk to toggle activation:
    /// streaming output types characters at the cursor while the user is still
    /// holding the hotkey, which clobbers libinput's held-key state tracker on
    /// Hyprland/Sway/River. Which engines stream, and when, is
    /// [`Config::streaming_enabled`]; a new streaming backend adds an arm to
    /// [`Config::streaming_requested`], without editing the daemon. With
    /// `[output] streaming_commit = "on_stop"` nothing is typed until the
    /// recording stops, so push-to-talk is safe.
    pub fn streaming_active(&self) -> bool {
        self.output.streaming_commit == super::StreamingCommit::Live && self.streaming_enabled()
    }

    /// Returns true when any configured hotkey involves a modifier key (either
    /// as a chord modifier or as any trigger key itself), where holding the
    /// key while streaming types characters would trigger shortcuts.
    fn hotkey_uses_modifier(&self) -> bool {
        if !self.hotkey.modifiers.is_empty() {
            return true;
        }
        self.hotkey.all_keys().iter().any(|key| {
            let normalized = key.trim().to_ascii_uppercase();
            let stripped = normalized.strip_prefix("KEY_").unwrap_or(&normalized);
            matches!(
                stripped,
                "LEFTCTRL"
                    | "LCTRL"
                    | "RIGHTCTRL"
                    | "RCTRL"
                    | "LEFTALT"
                    | "LALT"
                    | "RIGHTALT"
                    | "RALT"
                    | "LEFTMETA"
                    | "LMETA"
                    | "RIGHTMETA"
                    | "RMETA"
                    | "LEFTSHIFT"
                    | "LSHIFT"
                    | "RIGHTSHIFT"
                    | "RSHIFT"
                    | "CTRL"
                    | "CONTROL"
                    | "LEFTCONTROL"
                    | "RIGHTCONTROL"
                    | "ALT"
                    | "OPTION"
                    | "LEFTOPT"
                    | "RIGHTOPT"
                    | "LEFTOPTION"
                    | "RIGHTOPTION"
                    | "META"
                    | "SUPER"
                    | "CMD"
                    | "COMMAND"
                    | "LEFTCMD"
                    | "RIGHTCMD"
                    | "LEFTCOMMAND"
                    | "RIGHTCOMMAND"
                    | "SHIFT"
            )
        })
    }

    /// Returns true when startup must replace push-to-talk with toggle mode.
    ///
    /// Only a compositor-managed release binding loses the release while text
    /// is typed at the cursor, or a modifier-based evdev hotkey whose held
    /// modifier would turn streamed characters into shortcuts.
    pub fn streaming_requires_toggle_activation(&self) -> bool {
        self.streaming_active() && (!self.hotkey.enabled || self.hotkey_uses_modifier())
    }

    /// Clone this config for meeting (long-form) transcription: the
    /// `meeting start` choices in `start`, then engine-specific adjustments.
    ///
    /// - **Engine, model, language** from `start`. A model alone selects its
    ///   own engine; an engine alone keeps that engine's configured model. A
    ///   language is refused for a checkpoint that takes none.
    /// - **Soniox:** forces `async_api = true`. Meetings feed fixed-size audio
    ///   chunks (30s default) to `Transcriber::transcribe()` — the realtime WS
    ///   would open a fresh socket per chunk, pay connect latency, and bill by
    ///   WS-duration. The async REST path (`stt-async-v6`) is purpose-built
    ///   for this: bills audio-seconds, gives higher accuracy, integrates with
    ///   speaker diarization, and survives network hiccups.
    ///
    /// The dictation path still reads the raw config, so a user who set
    /// `async_api = false` (the default) keeps live-partial WS dictation while
    /// meetings transparently use the async API. Whether the engine and model
    /// are compiled in and installed is checked by the caller.
    pub fn with_meeting_mode_overrides(
        &self,
        start: &super::MeetingStartOptions,
    ) -> Result<Self, String> {
        let mut cfg = self.clone();

        let engine = match start.engine.as_deref() {
            Some(name) => Some(crate::config_set::parse_engine(name).ok_or_else(|| {
                format!(
                    "Unknown engine '{}'. Engines: {}",
                    name,
                    crate::config_set::ENGINE_NAMES.join(", ")
                )
            })?),
            None => None,
        };
        match (start.model.as_deref(), engine) {
            (Some(model), engine) => {
                let resolved = crate::model_catalog::resolve_model(model).ok_or_else(|| {
                    format!(
                        "Unknown model '{}'. Run `voxtype info models` to list available models.",
                        model
                    )
                })?;
                let model_engine: TranscriptionEngine = resolved
                    .engine
                    .parse()
                    .map_err(|_| format!("Model '{}' belongs to an unknown engine", model))?;
                if let Some(engine) = engine.filter(|e| *e != model_engine) {
                    return Err(format!(
                        "Model '{}' is a {} model, not a {} model",
                        model,
                        model_engine.name(),
                        engine.name()
                    ));
                }
                cfg = crate::model_catalog::override_config(&cfg, model_engine, &resolved.model);
            }
            (None, Some(engine)) => cfg.engine = engine,
            (None, None) => {}
        }

        if let Some(language) = start.language.as_deref() {
            let menu = crate::language_selection::LanguageMenu::for_config(&cfg);
            let offered = menu.choices.iter().any(|(code, _)| *code == language);
            if !offered && menu.current != language {
                return Err(format!(
                    "Language '{}' is not available for {}: {}",
                    language, menu.context, menu.explanation
                ));
            }
            match cfg.engine {
                TranscriptionEngine::Whisper => {
                    cfg.whisper.language = super::LanguageConfig::Single(language.to_string())
                }
                TranscriptionEngine::Cohere => {
                    cfg.cohere.get_or_insert_with(Default::default).language = language.to_string()
                }
                TranscriptionEngine::TinyAsr => {
                    cfg.tinyasr.get_or_insert_with(Default::default).language =
                        super::LanguageConfig::from_comma_separated(language)
                }
                _ => {}
            }
        }

        if matches!(cfg.engine, TranscriptionEngine::Soniox) {
            if let Some(ref mut sx) = cfg.soniox {
                if !sx.async_api {
                    sx.async_api = true;
                    tracing::info!(
                        "Soniox meeting mode: routing to async API ({}); dictation path unchanged",
                        sx.resolved_model()
                    );
                }
            }
        }
        Ok(cfg)
    }

    /// System-wide config path used as a fallback when no user config exists.
    pub const SYSTEM_PATH: &'static str = "/etc/voxtype/config.toml";

    /// Default user config file path: `<config_dir>/config.toml`, or the file
    /// given with `--config` once [`Config::set_path_override`] has run.
    pub fn default_path() -> Option<PathBuf> {
        if let Some(path) = CONFIG_PATH_OVERRIDE.get() {
            return Some(path.clone());
        }
        Self::config_dir().map(|dir| dir.join("config.toml"))
    }

    /// Make `default_path()` return the `--config` file for the rest of the
    /// process. Setup commands write the config through `default_path()`, so
    /// without this `voxtype --config X setup model --set M` edited the
    /// user's real config instead of X.
    pub fn set_path_override(path: PathBuf) {
        let _ = CONFIG_PATH_OVERRIDE.set(path);
    }

    /// The `--config` file this process was started with, if any, for
    /// passing on to child `voxtype` processes.
    pub fn path_override() -> Option<PathBuf> {
        CONFIG_PATH_OVERRIDE.get().cloned()
    }

    /// Get the system-wide config file path.
    ///
    /// `VOXTYPE_TEST_SYSTEM_CONFIG` replaces it, so integration tests can
    /// put a system config in a temp dir instead of reading the real `/etc`.
    pub fn system_path() -> PathBuf {
        std::env::var_os("VOXTYPE_TEST_SYSTEM_CONFIG")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(Self::SYSTEM_PATH))
    }

    /// Resolve which config file should actually be loaded, in priority order:
    /// 1. User config (`~/.config/voxtype/config.toml`)
    /// 2. System-wide config (`/etc/voxtype/config.toml`)
    ///
    /// Returns `None` if neither exists, in which case the caller should fall
    /// back to built-in defaults. This does not consider the `--config` CLI
    /// flag; callers handle that explicitly.
    ///
    /// A user config that is a symlink counts as present even when the file
    /// it names is missing (a Stow tree that is not mounted). Loading it
    /// gives defaults with a warning, and saving creates the file it names.
    /// Falling back to the system config instead made `config set` and
    /// `history pause` write `/etc/voxtype/config.toml`.
    pub fn resolve_existing_path() -> Option<PathBuf> {
        Self::resolve_existing_in(Self::default_path(), Self::system_path())
    }

    fn resolve_existing_in(user: Option<PathBuf>, system: PathBuf) -> Option<PathBuf> {
        if let Some(user) = user {
            if std::fs::symlink_metadata(&user).is_ok() {
                return Some(user);
            }
        }
        system.exists().then_some(system)
    }

    /// Get the runtime directory for ephemeral files (state, sockets)
    pub fn runtime_dir() -> PathBuf {
        Self::runtime_dir_from(std::env::var("XDG_RUNTIME_DIR").ok())
    }

    /// Create and validate the private directory used for local IPC.
    ///
    /// Runtime files include sockets and command triggers, so accepting a
    /// directory owned by another account (or a symlink planted in `/tmp`)
    /// would let that account impersonate the daemon or inject commands.
    pub fn ensure_runtime_dir() -> std::io::Result<PathBuf> {
        let path = Self::runtime_dir();
        Self::ensure_runtime_dir_at(&path)?;
        Ok(path)
    }

    #[cfg(unix)]
    fn ensure_runtime_dir_at(path: &std::path::Path) -> std::io::Result<()> {
        use std::fs::{DirBuilder, OpenOptions, Permissions};
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};

        match DirBuilder::new().recursive(true).mode(0o700).create(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }

        // O_NOFOLLOW closes the symlink race between creation and validation.
        // Holding the directory fd also means chmod and the final checks all
        // refer to the object we actually opened.
        let directory = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)?;
        let metadata = directory.metadata()?;
        let expected_uid = unsafe { libc::geteuid() };
        if metadata.uid() != expected_uid {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!(
                    "runtime directory {} is owned by uid {}, expected uid {}",
                    path.display(),
                    metadata.uid(),
                    expected_uid
                ),
            ));
        }

        if metadata.mode() & 0o077 != 0 {
            directory.set_permissions(Permissions::from_mode(0o700))?;
        }

        let metadata = directory.metadata()?;
        if !metadata.is_dir() || metadata.uid() != expected_uid || metadata.mode() & 0o077 != 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("runtime directory {} is not private", path.display()),
            ));
        }
        Ok(())
    }

    /// Use XDG_RUNTIME_DIR if available, otherwise fall back to
    /// [`Self::runtime_dir_fallback`].
    fn runtime_dir_from(xdg_runtime_dir: Option<String>) -> PathBuf {
        match xdg_runtime_dir {
            Some(path) => PathBuf::from(path).join("voxtype"),
            None => Self::runtime_dir_fallback(),
        }
    }

    /// macOS never sets XDG_RUNTIME_DIR, and a fixed /tmp/voxtype is shared
    /// by every account on the Mac: /tmp is sticky, so one user's lock files
    /// block the daemon and menubar of every other user. The per-user
    /// `$TMPDIR` (what `temp_dir()` returns there) is private to the user.
    #[cfg(target_os = "macos")]
    fn runtime_dir_fallback() -> PathBuf {
        std::env::temp_dir().join("voxtype")
    }

    /// XDG_RUNTIME_DIR is normally set on Linux. For unusual sessions that
    /// omit it, include the effective uid so an attacker cannot reserve the
    /// shared `/tmp/voxtype` name before the daemon starts.
    #[cfg(not(target_os = "macos"))]
    fn runtime_dir_fallback() -> PathBuf {
        PathBuf::from(format!("/tmp/voxtype-{}", unsafe { libc::geteuid() }))
    }

    /// Resolve the state file path from config
    /// Returns None if state_file is not configured or explicitly disabled
    /// Returns the resolved path if set to "auto" or an explicit path
    pub fn resolve_state_file(&self) -> Option<PathBuf> {
        self.state_file
            .as_ref()
            .and_then(|path| match path.to_lowercase().as_str() {
                "disabled" | "none" | "off" | "false" => None,
                "auto" => Some(Self::runtime_dir().join("state")),
                _ => Some(PathBuf::from(path)),
            })
    }

    /// Voxtype's user config directory, honoring `$XDG_CONFIG_HOME` (default
    /// `~/.config`) on every platform including macOS, where the `directories`
    /// crate would use `~/Library/Application Support` and ignore XDG (#448).
    pub fn config_dir() -> Option<PathBuf> {
        Self::xdg_dir(
            "XDG_CONFIG_HOME",
            ".config",
            directories::ProjectDirs::from("", "", "voxtype").map(|d| d.config_dir().to_path_buf()),
        )
    }

    /// Voxtype's user data directory (parent of the models dir), honoring
    /// `$XDG_DATA_HOME` (default `~/.local/share`); same scheme as [`Config::config_dir`].
    pub fn data_dir() -> PathBuf {
        Self::xdg_dir(
            "XDG_DATA_HOME",
            ".local/share",
            directories::ProjectDirs::from("", "", "voxtype").map(|d| d.data_dir().to_path_buf()),
        )
        .unwrap_or_else(|| PathBuf::from("."))
    }

    /// Voxtype's user state directory, honoring `$XDG_STATE_HOME` (default
    /// `~/.local/state`). Holds durable records voxtype writes about itself,
    /// such as declined model upgrade offers, which never belong in the
    /// user-edited config file.
    pub fn state_dir() -> PathBuf {
        Self::xdg_dir("XDG_STATE_HOME", ".local/state", None)
            .unwrap_or_else(|| Self::data_dir().join("state"))
    }

    /// Resolve a `voxtype` user dir. An explicit absolute `$xdg_var` wins;
    /// otherwise `$HOME/<default_rel>/voxtype`. Falls back to an existing
    /// `legacy` platform-native dir so an upgrade never orphans a prior install.
    fn xdg_dir(xdg_var: &str, default_rel: &str, legacy: Option<PathBuf>) -> Option<PathBuf> {
        if let Some(base) = std::env::var_os(xdg_var)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
        {
            return Some(base.join("voxtype"));
        }
        let xdg = std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(|h| PathBuf::from(h).join(default_rel).join("voxtype"));
        match (xdg, legacy) {
            (Some(x), Some(l)) if x != l && !x.exists() && l.exists() => Some(l),
            (Some(x), _) => Some(x),
            (None, l) => l,
        }
    }

    /// Get the models directory path
    pub fn models_dir() -> PathBuf {
        Self::data_dir().join("models")
    }

    /// Ensure all required directories exist
    /// Creates: config dir, data dir, and models dir
    pub fn ensure_directories() -> std::io::Result<()> {
        // Create config directory
        if let Some(config_dir) = Self::config_dir() {
            std::fs::create_dir_all(&config_dir)?;
            tracing::debug!("Ensured config directory exists: {:?}", config_dir);
        }

        // Create models directory (includes data dir)
        let models_dir = Self::models_dir();
        std::fs::create_dir_all(&models_dir)?;
        tracing::debug!("Ensured models directory exists: {:?}", models_dir);
        cachedir::ensure_tag(&models_dir)
            .unwrap_or_else(|e| tracing::warn!("could not tag models dir: {e}"));

        Ok(())
    }

    /// The configured section of `engine`, or `None` when the config has no
    /// table for it. Whisper's section always exists, and so does the
    /// section of a cloud engine on the shared key resolver, which runs on
    /// its defaults without a table. One of the two
    /// exhaustive matches over engines in the config (#472).
    pub fn section(&self, engine: TranscriptionEngine) -> Option<&dyn EngineSection> {
        fn dyn_ref<T: EngineSection>(section: &Option<T>) -> Option<&dyn EngineSection> {
            section.as_ref().map(|s| s as &dyn EngineSection)
        }
        match engine {
            TranscriptionEngine::Whisper => Some(&self.whisper),
            TranscriptionEngine::Parakeet => dyn_ref(&self.parakeet),
            TranscriptionEngine::Moonshine => dyn_ref(&self.moonshine),
            TranscriptionEngine::SenseVoice => dyn_ref(&self.sensevoice),
            TranscriptionEngine::Paraformer => dyn_ref(&self.paraformer),
            TranscriptionEngine::Dolphin => dyn_ref(&self.dolphin),
            TranscriptionEngine::Omnilingual => dyn_ref(&self.omnilingual),
            TranscriptionEngine::Cohere => dyn_ref(&self.cohere),
            TranscriptionEngine::Gguf => dyn_ref(&self.gguf),
            TranscriptionEngine::TinyAsr => dyn_ref(&self.tinyasr),
            TranscriptionEngine::OpenVino => dyn_ref(&self.openvino),
            TranscriptionEngine::Soniox => dyn_ref(&self.soniox),
            // A missing [deepgram] table runs on the defaults.
            TranscriptionEngine::Deepgram => match &self.deepgram {
                Some(deepgram) => Some(deepgram),
                None => Some(DeepgramConfig::defaults()),
            },
            // A missing [xai] table runs on the defaults.
            TranscriptionEngine::Xai => match &self.xai {
                Some(xai) => Some(xai),
                None => Some(XaiConfig::defaults()),
            },
            // A missing [assemblyai] table runs on the defaults.
            TranscriptionEngine::AssemblyAi => match &self.assemblyai {
                Some(assemblyai) => Some(assemblyai),
                None => Some(AssemblyAiConfig::defaults()),
            },
            // A missing [elevenlabs] table runs on the defaults.
            TranscriptionEngine::ElevenLabs => match &self.elevenlabs {
                Some(elevenlabs) => Some(elevenlabs),
                None => Some(ElevenLabsConfig::defaults()),
            },
            // A missing [voxtype-cloud] table runs on the defaults.
            TranscriptionEngine::VoxtypeCloud => match &self.voxtype_cloud {
                Some(cloud) => Some(cloud),
                None => Some(VoxtypeCloudConfig::defaults()),
            },
        }
    }

    /// Run `change` on the section of `engine`. A config without a table
    /// for it gets one, from the engine's defaults, only when `change`
    /// succeeds, so a refused change leaves the config exactly as it was.
    /// The other exhaustive match over engines in the config (#472).
    pub fn update_section<R, E>(
        &mut self,
        engine: TranscriptionEngine,
        change: impl FnOnce(&mut dyn EngineSection) -> Result<R, E>,
    ) -> Result<R, E> {
        fn update<T: EngineSection + Default, R, E>(
            slot: &mut Option<T>,
            change: impl FnOnce(&mut dyn EngineSection) -> Result<R, E>,
        ) -> Result<R, E> {
            match slot {
                Some(section) => change(section),
                None => {
                    let mut section = T::default();
                    let result = change(&mut section)?;
                    *slot = Some(section);
                    Ok(result)
                }
            }
        }
        match engine {
            TranscriptionEngine::Whisper => change(&mut self.whisper),
            TranscriptionEngine::Parakeet => update(&mut self.parakeet, change),
            TranscriptionEngine::Moonshine => update(&mut self.moonshine, change),
            TranscriptionEngine::SenseVoice => update(&mut self.sensevoice, change),
            TranscriptionEngine::Paraformer => update(&mut self.paraformer, change),
            TranscriptionEngine::Dolphin => update(&mut self.dolphin, change),
            TranscriptionEngine::Omnilingual => update(&mut self.omnilingual, change),
            TranscriptionEngine::Cohere => update(&mut self.cohere, change),
            TranscriptionEngine::Gguf => update(&mut self.gguf, change),
            TranscriptionEngine::TinyAsr => update(&mut self.tinyasr, change),
            TranscriptionEngine::OpenVino => update(&mut self.openvino, change),
            TranscriptionEngine::Soniox => update(&mut self.soniox, change),
            TranscriptionEngine::Deepgram => update(&mut self.deepgram, change),
            TranscriptionEngine::Xai => update(&mut self.xai, change),
            TranscriptionEngine::AssemblyAi => update(&mut self.assemblyai, change),
            TranscriptionEngine::ElevenLabs => update(&mut self.elevenlabs, change),
            TranscriptionEngine::VoxtypeCloud => update(&mut self.voxtype_cloud, change),
        }
    }

    /// The active engine's API key and where it came from, for a cloud
    /// engine that uses the shared resolver; `None` for every other engine.
    /// A missing table means the engine's defaults, so only the
    /// environment, the systemd credential and the default key file apply.
    pub fn active_api_key(
        &self,
    ) -> Option<Result<super::credentials::ApiKey, super::credentials::KeyError>> {
        let spec = self.engine.info().key?;
        let key_file = self.active_section().and_then(|s| s.api_key_file());
        Some(spec.resolve(key_file))
    }

    /// The active engine's section, if the config has one.
    pub fn active_section(&self) -> Option<&dyn EngineSection> {
        self.section(self.engine)
    }

    /// Check if on-demand model loading is enabled for the active engine
    pub fn on_demand_loading(&self) -> bool {
        self.active_section()
            .is_some_and(|section| section.on_demand_loading())
    }

    /// Seconds of daemon inactivity before resident local models are unloaded
    /// (`0` = never unload). Prefers `[inference] unload_after_idle_secs` when
    /// set, falling back to the top-level `unload_after_idle_secs` alias.
    pub fn unload_after_idle_secs(&self) -> u64 {
        if self.inference.unload_after_idle_secs_explicit
            || self.inference.unload_after_idle_secs > 0
        {
            self.inference.unload_after_idle_secs
        } else {
            self.unload_after_idle_secs.unwrap_or(0)
        }
    }

    /// Explicitly set `unload_after_idle_secs` (e.g. from CLI `--unload-after-idle-secs`),
    /// overriding any top-level alias even when set to `0`.
    pub fn set_unload_after_idle_secs(&mut self, secs: u64) {
        self.inference.unload_after_idle_secs = secs;
        self.inference.unload_after_idle_secs_explicit = true;
        self.unload_after_idle_secs = None;
    }

    /// Effective eager chunking config, preferring `[eager]` over the
    /// deprecated `[whisper] eager_processing` / `eager_chunk_secs` fallbacks.
    pub fn effective_eager(&self) -> EagerConfig {
        EagerConfig::resolve(
            self.eager.as_ref(),
            EagerConfig::from_legacy_whisper(&self.whisper),
        )
    }

    /// Effective eager config without emitting a deprecation warning.
    pub(crate) fn effective_eager_quiet(&self) -> EagerConfig {
        EagerConfig::resolve_quiet(
            self.eager.as_ref(),
            EagerConfig::from_legacy_whisper(&self.whisper),
        )
    }

    /// Whether eager chunked transcription during recording is enabled.
    pub fn eager_enabled(&self) -> bool {
        self.effective_eager().enabled
    }

    /// Nominal chunk length in seconds for eager chunked transcription.
    pub fn eager_chunk_secs(&self) -> f32 {
        self.effective_eager().chunk_secs
    }

    /// Mutable access to `[eager]`, seeding from the legacy `[whisper]` fields
    /// when `[eager]` was absent so overriding one field keeps the other.
    pub fn eager_mut_seeded(&mut self) -> &mut EagerConfig {
        let legacy = EagerConfig::from_legacy_whisper(&self.whisper);
        self.eager.get_or_insert(legacy)
    }

    /// The one language the active engine was told to write, if its own
    /// settings name one.
    ///
    /// This is the engine's answer and nothing else: the tray's language
    /// selector and the history entry report it. Text cleanup asks
    /// [`Self::text_language`], which starts here and then considers the
    /// model and the user's declared dictation language.
    ///
    /// Returns `None` for automatic detection, for a constrained detection
    /// set, and for engines without a language setting.
    pub fn active_language(&self) -> Option<&str> {
        match self.engine_language() {
            EngineLanguage::Fixed(code) => Some(code),
            EngineLanguage::OneOf(_) | EngineLanguage::Open => None,
        }
    }

    /// What the active engine's own settings say about the language of the
    /// text it writes.
    ///
    /// Engines disagree about where language lives, and several do not take
    /// a language at all (they detect it, or their model is single-language).
    pub(crate) fn engine_language(&self) -> EngineLanguage<'_> {
        // Engines without a language setting detect it, or their model is
        // fixed to one; `model_language` knows which.
        if self.engine.info().language_key.is_none() {
            return EngineLanguage::Open;
        }
        self.active_section()
            .map_or(EngineLanguage::Open, |section| section.language())
    }

    /// The config key [`Self::engine_language`] reads for the active engine,
    /// for messages that tell the user what to change. Engines without a
    /// language setting name `text.language`, the only one that applies.
    pub(crate) fn engine_language_key(&self) -> &'static str {
        self.engine.info().language_key.unwrap_or("text.language")
    }

    /// Point the active engine's own language setting at `language`, the
    /// value of `--language`, `VOXTYPE_LANGUAGE` or a per-recording
    /// `record start --language`. Returns the key it set.
    ///
    /// Only Whisper takes a comma-separated set (constrained detection), and
    /// Soniox reads one as its language hints, with `auto` clearing them.
    /// Every other engine with a language setting takes one code. Cohere has
    /// no automatic detection and takes only the codes its checkpoint knows.
    ///
    /// `Err` says why nothing changed: an engine with no language setting
    /// (its model decides), or a value that engine cannot take. Callers warn
    /// and keep the configured language rather than refuse to start.
    pub fn set_engine_language(&mut self, language: &str) -> Result<&'static str, String> {
        let language = language.trim();
        let key = self.engine_language_key();
        let engine = self.engine;
        if language.is_empty() {
            return Err(format!("An empty language leaves {key} unchanged"));
        }
        if engine.info().language_key.is_none() {
            return Err(format!(
                "The {} engine has no language setting (its model decides the \
                 language), so language '{language}' is ignored. For text cleanup, \
                 set text.language instead",
                engine.name()
            ));
        }
        self.update_section(engine, |section| section.set_language(language, key))?;
        Ok(key)
    }

    /// [`Self::set_engine_language`] for a language given outside the
    /// config file (`source` names where), warning once per process when
    /// the active engine cannot take it. Daemons reload their config, and
    /// one warning in the log is enough.
    pub fn apply_language_override(&mut self, language: &str, source: &str) {
        static WARNED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
        match self.set_engine_language(language) {
            Ok(key) => tracing::debug!("{source}: {key} = {language:?}"),
            Err(why) => {
                let message = format!("{source}: {why}");
                let mut warned = WARNED.lock().unwrap_or_else(|e| e.into_inner());
                if !warned.contains(&message) {
                    tracing::warn!("{message}");
                    warned.push(message);
                }
            }
        }
    }

    /// The one language the selected model can write, when the model
    /// registry knows the model and says it has only one: an English-only
    /// checkpoint is `Some("en")`. `None` for a multilingual model, a custom
    /// model path, and a remote Whisper server, whose model is not ours to
    /// look up.
    pub fn model_language(&self) -> Option<&'static str> {
        if self.engine == TranscriptionEngine::Whisper
            && self.whisper.effective_mode() == super::WhisperMode::Remote
        {
            return None;
        }
        crate::setup::model::model_only_language(self.engine, self.model_name())
    }

    /// The language text cleanup should treat finished dictation as, and
    /// where that answer came from. `None` means unknown: language-specific
    /// stages keep their language-neutral behaviour and English-only ones
    /// (LARD, #696) do not run.
    ///
    /// In order:
    ///
    /// 1. A language the engine was told to write wins outright. Whatever
    ///    else is configured, cleanup for one language never runs on text
    ///    the engine was told to produce in another.
    /// 2. A model that can only write one language settles it next: an
    ///    English-only model counts as English with nothing set anywhere.
    /// 3. Otherwise the language the user declared in `text.language`.
    ///
    /// When the engine's detection is limited to a set (a Whisper language
    /// array, Soniox hints), 2 and 3 only count if the set includes them: a
    /// declared language the engine was told not to detect is a
    /// contradiction, and the answer is unknown rather than a guess.
    pub fn text_language_source(&self) -> Option<(&str, TextLanguageSource)> {
        let allowed = match self.engine_language() {
            EngineLanguage::Fixed(code) => return Some((code, TextLanguageSource::Engine)),
            EngineLanguage::OneOf(codes) => Some(codes),
            EngineLanguage::Open => None,
        };
        let (code, source) = match self.model_language() {
            Some(code) => (code, TextLanguageSource::Model),
            None => (self.text.declared_language()?, TextLanguageSource::Declared),
        };
        let base = |code: &str| code.split(['-', '_']).next().map(str::to_ascii_lowercase);
        match allowed {
            Some(codes) if !codes.iter().any(|allowed| base(allowed) == base(code)) => None,
            _ => Some((code, source)),
        }
    }

    /// Why a declared `text.language` is not what text cleanup uses, as one
    /// sentence, or `None` when nothing is declared or the declaration is in
    /// effect (or merely repeats what the engine or model already says).
    ///
    /// `voxtype config set` and the settings panel show this, so a
    /// declaration that the engine's language or the model overrides is
    /// never left looking as if it applied.
    pub fn text_language_conflict(&self) -> Option<String> {
        let declared = self.text.declared_language()?;
        let base = |code: &str| code.split(['-', '_']).next().map(str::to_ascii_lowercase);
        let key = self.engine_language_key();
        let (used, because) = match self.text_language_source() {
            Some((_, TextLanguageSource::Declared)) => return None,
            Some((code, _)) if base(code) == base(declared) => return None,
            Some((code, TextLanguageSource::Engine)) => (
                Some(code),
                format!("{key} is {code}, and the engine's language wins"),
            ),
            Some((code, _)) => (
                Some(code),
                format!("{} only writes {code}", self.model_name()),
            ),
            None => (
                None,
                format!("{key} limits detection to languages that do not include it"),
            ),
        };
        Some(match used {
            Some(code) => format!(
                "text.language is {declared}, but text cleanup treats dictation as {code}: {because}"
            ),
            None => format!(
                "text.language is {declared}, but text cleanup does not use it: {because}"
            ),
        })
    }

    /// [`Self::text_language_source`] without the source: what to hand the
    /// text processor.
    pub fn text_language(&self) -> Option<&str> {
        self.text_language_source().map(|(code, _)| code)
    }

    /// Whether the active backend configuration emits plain text that needs
    /// punctuation restoration and true-casing. This is an allow-list so a
    /// new engine keeps its native output until its behavior is tested.
    pub fn needs_punctuation_casing(&self) -> bool {
        self.engine.info().always_plain_text
            || self
                .active_section()
                .is_some_and(|section| section.needs_punctuation_casing())
    }

    /// Whether the active engine will run its streaming pipeline: the audio is
    /// transcribed while it is recorded, whether the text is typed live or held
    /// until the stop. False with on-demand loading: nothing is preloaded, so
    /// the daemon never starts a streaming session and every dictation is batch.
    ///
    /// The Whisper arm of the transcriber factory decides from this; the other
    /// arms read their engine's own `streaming` flag.
    ///
    /// [`Config::streaming_active`] says whether that text is typed while
    /// recording, which is when the completed-transcript hooks cannot run
    /// (#581) and push-to-talk is promoted to toggle.
    pub fn streaming_enabled(&self) -> bool {
        !self.on_demand_loading() && self.streaming_requested()
    }

    /// The `[streaming]` section, when sentence mode will run: it is on, the
    /// engine runs its model in this process, and the model stays loaded.
    pub fn sentence_streaming(&self) -> Option<&StreamingConfig> {
        self.sentence_streaming_requested()
            .filter(|_| !self.on_demand_loading())
    }

    /// [`Self::sentence_streaming`] without the on-demand loading check. Every
    /// sentence is a decode of its own, so an engine that loads its model or
    /// calls a server for each one is left out, and so is one that streams in
    /// its own way.
    pub(crate) fn sentence_streaming_requested(&self) -> Option<&StreamingConfig> {
        let section = self.streaming.as_ref().filter(|s| s.sentence_mode)?;
        let usable = match self.engine {
            TranscriptionEngine::Whisper => {
                self.whisper.configured_mode() == super::WhisperMode::Local
                    && !self.whisper.gpu_isolation
            }
            // Their `streaming` selects the sliding window, which sentence mode
            // replaces.
            TranscriptionEngine::OpenVino | TranscriptionEngine::Cohere => true,
            TranscriptionEngine::Parakeet
                if self.parakeet.as_ref().is_some_and(|parakeet| {
                    parakeet.streaming == super::ParakeetStreamingMode::Window
                }) =>
            {
                true
            }
            engine => {
                engine.info().local_model
                    && !self
                        .active_section()
                        .is_some_and(|engine| engine.streaming_active())
            }
        };
        usable.then_some(section)
    }

    /// Whether the active engine would stream with its model loaded: its
    /// section turns streaming on and, for Whisper, the mode is local.
    /// [`Config::streaming_enabled`] adds the on-demand loading check.
    pub(crate) fn streaming_requested(&self) -> bool {
        if let Some(section) = self.sentence_streaming_requested() {
            // With a profile set, ordinary recordings are not live.
            return section.profile.is_none();
        }
        match self.engine {
            TranscriptionEngine::Whisper => {
                self.whisper.streaming
                    && self.whisper.configured_mode() == super::WhisperMode::Local
            }
            _ => self
                .active_section()
                .is_some_and(|section| section.streaming_active()),
        }
    }

    /// Get the model name/path for the active engine (for logging)
    pub fn model_name(&self) -> &str {
        self.active_section()
            .map_or(self.engine.info().unconfigured_model, |section| {
                section.model()
            })
    }

    /// The active engine's GGUF settings when it runs a `.gguf` model. voxtype
    /// hands those to `voxtype-gguf-worker` instead of loading them itself,
    /// so they run on `<section>.gguf_backend` whatever the main binary's
    /// variant is.
    pub fn active_gguf(&self) -> Option<ActiveGguf<'_>> {
        let (model, backend) = self.active_section()?.gguf()?;
        Some(ActiveGguf {
            section: self.engine.name(),
            model,
            backend,
        })
    }

    /// Make `engine` active with `model` as its model, materializing the
    /// engine's section from defaults when the config doesn't have one.
    pub fn set_model_for(&mut self, engine: TranscriptionEngine, model: &str) {
        self.engine = engine;
        let set: Result<(), std::convert::Infallible> = self.update_section(engine, |section| {
            section.set_model(model);
            Ok(())
        });
        let Ok(()) = set;
    }

    /// Get a named profile by name
    /// Returns None if the profile doesn't exist
    pub fn get_profile(&self, name: &str) -> Option<&Profile> {
        self.profiles.get(name)
    }

    /// List all available profile names
    pub fn profile_names(&self) -> Vec<&String> {
        self.profiles.keys().collect()
    }
}

impl TrayConfig {
    /// Apply `VOXTYPE_*` environment overrides to this section.
    pub(crate) fn apply_env(&mut self, env: &crate::config::load::Env) {
        if let Some(value) = env.var("VOXTYPE_TRAY_ENABLED") {
            self.enabled = crate::config::load::parse_bool_env(&value);
        }
    }
}

impl OmarchyConfig {
    /// Apply `VOXTYPE_*` environment overrides to this section.
    pub(crate) fn apply_env(&mut self, env: &crate::config::load::Env) {
        if let Some(value) = env.var("VOXTYPE_OMARCHY_LINK_SETTINGS_PLUGIN") {
            self.link_settings_plugin = crate::config::load::parse_bool_env(&value);
        }
    }
}

impl Config {
    /// Apply `VOXTYPE_LOCAL_ENGINE`, `VOXTYPE_CLOUD_ENGINE`, and
    /// `VOXTYPE_DICTATION_SOURCE`. A value that does not fit is warned about
    /// and ignored, like the other environment variables.
    pub(crate) fn apply_dictation_env(&mut self, env: &crate::config::load::Env) {
        use super::DictationSource;
        if let Some(name) = env.var("VOXTYPE_LOCAL_ENGINE") {
            if let Err(why) = self.set_setup_engine(DictationSource::Local, &name) {
                tracing::warn!("VOXTYPE_LOCAL_ENGINE is ignored: {why}");
            }
        }
        if let Some(name) = env.var("VOXTYPE_CLOUD_ENGINE") {
            if let Err(why) = self.set_setup_engine(DictationSource::Cloud, &name) {
                tracing::warn!("VOXTYPE_CLOUD_ENGINE is ignored: {why}");
            }
        }
        if let Some(value) = env.var("VOXTYPE_DICTATION_SOURCE") {
            match value.parse::<DictationSource>() {
                Ok(source) => self.set_dictation_source(source),
                Err(_) => tracing::warn!(
                    "VOXTYPE_DICTATION_SOURCE is ignored: '{value}' is not local or cloud"
                ),
            }
        }
        if let Some(value) = env.var("VOXTYPE_LOCAL_FALLBACK") {
            self.dictation.local_fallback = crate::config::load::parse_bool_env(&value);
        }
        if let Some(value) = env.var("VOXTYPE_FALLBACK_ON_EMPTY") {
            self.dictation.fallback_on_empty = crate::config::load::parse_bool_env(&value);
        }
    }

    /// Apply `VOXTYPE_ENGINE` and then `VOXTYPE_LANGUAGE`, which sets the
    /// language of the engine chosen here. Runs before the engine-specific
    /// variables so `VOXTYPE_GGUF_LANGUAGE` still wins for GGUF (#860).
    pub(crate) fn apply_engine_env(&mut self, env: &crate::config::load::Env) {
        if let Some(engine) = env.var("VOXTYPE_ENGINE") {
            match engine.parse::<TranscriptionEngine>() {
                Ok(e) => self.select_engine(e),
                Err(_) => tracing::warn!("Unknown VOXTYPE_ENGINE value: {}", engine),
            }
        }
        if let Some(lang) = env.var("VOXTYPE_LANGUAGE") {
            self.apply_language_override(&lang, "VOXTYPE_LANGUAGE");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::hotkey::default_hotkey_key;
    use super::super::ParakeetModelType;
    use super::super::{ActivationMode, ElevenLabsMode, OutputMode};
    use super::*;

    #[test]
    fn omarchy_panel_linking_defaults_on_and_can_be_turned_off() {
        assert!(Config::default().omarchy.link_settings_plugin);
        let old: Config = toml::from_str("[tray]\nenabled = true\n").unwrap();
        assert!(
            old.omarchy.link_settings_plugin,
            "configs without [omarchy] keep it on"
        );
        let off: Config = toml::from_str("[omarchy]\nlink_settings_plugin = false\n").unwrap();
        assert!(!off.omarchy.link_settings_plugin);
    }

    #[test]
    fn punctuation_casing_tracks_exact_engine_output_capability() {
        let mut config = Config::default();
        assert!(!config.needs_punctuation_casing());

        config.engine = TranscriptionEngine::Paraformer;
        assert!(config.needs_punctuation_casing());
        config.engine = TranscriptionEngine::Dolphin;
        assert!(config.needs_punctuation_casing());
        config.engine = TranscriptionEngine::Omnilingual;
        assert!(config.needs_punctuation_casing());

        config.engine = TranscriptionEngine::SenseVoice;
        config.sensevoice = Some(SenseVoiceConfig::default());
        assert!(!config.needs_punctuation_casing());
        config.sensevoice.as_mut().unwrap().use_itn = false;
        assert!(config.needs_punctuation_casing());

        config.engine = TranscriptionEngine::Parakeet;
        config.parakeet = Some(ParakeetConfig::default());
        assert!(!config.needs_punctuation_casing());
        config.parakeet.as_mut().unwrap().model_type = Some(ParakeetModelType::Ctc);
        assert!(config.needs_punctuation_casing());

        for engine in [
            TranscriptionEngine::Moonshine,
            TranscriptionEngine::Cohere,
            TranscriptionEngine::OpenVino,
            TranscriptionEngine::Soniox,
        ] {
            config.engine = engine;
            assert!(!config.needs_punctuation_casing(), "{engine}");
        }

        // SenseVoice's GGUF punctuates and cases its own output through
        // transcribe.cpp's ITN, so the restorer must not run on it again.
        config.engine = TranscriptionEngine::Gguf;
        config.set_model_for(TranscriptionEngine::Gguf, "SenseVoiceSmall-Q8_0.gguf");
        assert_eq!(config.gguf.as_ref().unwrap().architecture, "sensevoice");
        assert!(!config.needs_punctuation_casing());
    }

    #[test]
    fn meeting_mode_forces_soniox_async_when_user_had_realtime() {
        let cfg = Config {
            engine: TranscriptionEngine::Soniox,
            soniox: Some(SonioxConfig {
                api_key: Some("k".into()),
                async_api: false,
                ..SonioxConfig::default()
            }),
            ..Config::default()
        };
        let meeting_cfg = cfg
            .with_meeting_mode_overrides(&super::super::MeetingStartOptions::default())
            .unwrap();
        assert!(meeting_cfg.soniox.as_ref().unwrap().async_api);
        // Original config untouched — dictation path keeps realtime.
        assert!(!cfg.soniox.as_ref().unwrap().async_api);
    }

    #[test]
    fn meeting_mode_preserves_explicit_soniox_async() {
        let cfg = Config {
            engine: TranscriptionEngine::Soniox,
            soniox: Some(SonioxConfig {
                api_key: Some("k".into()),
                async_api: true,
                ..SonioxConfig::default()
            }),
            ..Config::default()
        };
        let meeting_cfg = cfg
            .with_meeting_mode_overrides(&super::super::MeetingStartOptions::default())
            .unwrap();
        assert!(meeting_cfg.soniox.as_ref().unwrap().async_api);
    }

    #[test]
    fn meeting_mode_is_noop_for_non_soniox_engines() {
        let cfg = Config::default(); // engine = Whisper
        let meeting_cfg = cfg
            .with_meeting_mode_overrides(&super::super::MeetingStartOptions::default())
            .unwrap();
        assert_eq!(meeting_cfg.engine, cfg.engine);
        assert_eq!(meeting_cfg.whisper.model, cfg.whisper.model);
    }

    /// `[whisper] streaming` only takes effect in local mode: the transcriber
    /// factory ignores it for a remote or CLI backend, so nothing streams and
    /// push-to-talk must not be promoted to toggle.
    #[test]
    fn push_to_talk_is_promoted_only_when_whisper_streams() {
        let whisper = |mode: crate::config::WhisperMode| {
            let mut config = Config::default();
            config.whisper.streaming = true;
            config.whisper.mode = Some(mode);
            config
        };
        assert!(whisper(crate::config::WhisperMode::Local).streaming_active());
        assert!(!whisper(crate::config::WhisperMode::Remote).streaming_active());
        assert!(!whisper(crate::config::WhisperMode::Cli).streaming_active());
    }

    /// Push-to-talk is promoted to toggle for streaming that types while the
    /// key is held. Buffered streaming output types nothing until the stop,
    /// so it keeps push-to-talk.
    #[test]
    fn buffered_streaming_output_keeps_push_to_talk() {
        let mut whisper = Config::default();
        whisper.whisper.streaming = true;
        let parakeet = Config {
            engine: TranscriptionEngine::Parakeet,
            parakeet: Some(ParakeetConfig {
                streaming: super::super::ParakeetStreamingMode::Auto,
                ..ParakeetConfig::default()
            }),
            ..Config::default()
        };
        let parakeet_window = Config {
            engine: TranscriptionEngine::Parakeet,
            parakeet: Some(ParakeetConfig {
                streaming: super::super::ParakeetStreamingMode::Window,
                ..ParakeetConfig::default()
            }),
            ..Config::default()
        };
        let cohere = Config {
            engine: TranscriptionEngine::Cohere,
            cohere: Some(CohereConfig {
                streaming: true,
                ..CohereConfig::default()
            }),
            ..Config::default()
        };
        let gguf = Config {
            engine: TranscriptionEngine::Gguf,
            gguf: Some(GgufConfig {
                model: "moonshine-streaming-small-Q8_0.gguf".into(),
                architecture: "moonshine_streaming".into(),
                language: "en".into(),
                streaming: true,
                ..GgufConfig::default()
            }),
            ..Config::default()
        };
        let soniox = Config {
            engine: TranscriptionEngine::Soniox,
            soniox: Some(SonioxConfig {
                api_key: Some("k".into()),
                streaming: true,
                ..SonioxConfig::default()
            }),
            ..Config::default()
        };
        let openvino = Config {
            engine: TranscriptionEngine::OpenVino,
            openvino: Some(OpenVinoConfig {
                streaming: true,
                ..OpenVinoConfig::default()
            }),
            ..Config::default()
        };
        for mut config in [
            whisper,
            parakeet,
            parakeet_window,
            cohere,
            gguf,
            soniox,
            openvino,
        ] {
            assert!(config.streaming_active(), "{:?} live", config.engine);
            config.output.streaming_commit = crate::config::StreamingCommit::OnStop;
            assert!(!config.streaming_active(), "{:?} on_stop", config.engine);
        }
    }

    /// #581: the daemon has to know whether the streaming path is active so
    /// it can tell the user which of their `[text]` settings will be ignored.
    /// Getting this predicate wrong is worse than not warning at all: a false
    /// positive tells someone their working config is broken.
    #[test]
    fn streaming_enabled_tracks_the_engine_that_will_actually_run() {
        // Whisper streams only when asked to, and only locally: the factory
        // ignores `streaming` for a remote backend.
        assert!(!Config::default().streaming_enabled());
        let whisper = |mode: crate::config::WhisperMode| {
            let mut config = Config::default();
            config.whisper.streaming = true;
            config.whisper.mode = Some(mode);
            config
        };
        assert!(whisper(crate::config::WhisperMode::Local).streaming_enabled());
        assert!(!whisper(crate::config::WhisperMode::Remote).streaming_enabled());

        // OpenVINO wraps the same sliding-window engine.
        let openvino = |streaming: bool| Config {
            engine: TranscriptionEngine::OpenVino,
            openvino: Some(crate::config::OpenVinoConfig {
                streaming,
                ..crate::config::OpenVinoConfig::default()
            }),
            ..Config::default()
        };
        assert!(openvino(true).streaming_enabled());
        assert!(!openvino(false).streaming_enabled());

        // With on-demand loading nothing is preloaded, so the daemon never
        // starts a streaming session and every dictation is batch.
        let mut on_demand = whisper(crate::config::WhisperMode::Local);
        on_demand.whisper.on_demand_loading = true;
        assert!(!on_demand.streaming_enabled());
        let parakeet = |on_demand_loading: bool| Config {
            engine: TranscriptionEngine::Parakeet,
            parakeet: Some(crate::config::ParakeetConfig {
                streaming: super::super::ParakeetStreamingMode::Auto,
                on_demand_loading,
                ..crate::config::ParakeetConfig::default()
            }),
            ..Config::default()
        };
        assert!(parakeet(false).streaming_enabled());
        assert!(!parakeet(true).streaming_enabled());

        let cohere = |on_demand_loading: bool| Config {
            engine: TranscriptionEngine::Cohere,
            cohere: Some(crate::config::CohereConfig {
                streaming: true,
                on_demand_loading,
                ..crate::config::CohereConfig::default()
            }),
            ..Config::default()
        };
        assert!(cohere(false).streaming_enabled());
        assert!(!cohere(true).streaming_enabled());

        let gguf = |on_demand_loading: bool| Config {
            engine: TranscriptionEngine::Gguf,
            gguf: Some(crate::config::GgufConfig {
                model: "moonshine-streaming-small-Q8_0.gguf".into(),
                architecture: "moonshine_streaming".into(),
                language: "en".into(),
                streaming: true,
                on_demand_loading,
                ..crate::config::GgufConfig::default()
            }),
            ..Config::default()
        };
        assert!(gguf(false).streaming_enabled());
        assert!(!gguf(true).streaming_enabled());

        // Soniox streams by default, but the async API is batch: it uploads a
        // finished recording and polls, so the completed-transcript hooks do
        // run and must not be reported as ignored.
        let soniox = |async_api: bool| Config {
            engine: TranscriptionEngine::Soniox,
            soniox: Some(SonioxConfig {
                api_key: Some("k".into()),
                streaming: true,
                async_api,
                ..SonioxConfig::default()
            }),
            ..Config::default()
        };
        assert!(soniox(false).streaming_enabled());
        assert!(!soniox(true).streaming_enabled());

        // An engine selected without its config section cannot stream.
        let orphaned = Config {
            engine: TranscriptionEngine::Soniox,
            soniox: None,
            ..Config::default()
        };
        assert!(!orphaned.streaming_enabled());
    }

    #[test]
    fn test_default_config() {
        let config = Config::default();
        assert_eq!(config.hotkey.key, default_hotkey_key());
        assert_eq!(config.hotkey.mode, ActivationMode::PushToTalk);
        assert_eq!(config.audio.sample_rate, 16000);
        assert!(!config.audio.feedback.enabled);
        assert_eq!(config.whisper.model, "base.en");
        assert_eq!(config.output.mode, OutputMode::Type);
        assert!(!config.output.auto_submit);
        assert!(config.elevenlabs.is_none());
    }

    #[test]
    fn test_system_path_constant() {
        assert_eq!(
            Config::system_path(),
            PathBuf::from("/etc/voxtype/config.toml")
        );
        assert_eq!(Config::SYSTEM_PATH, "/etc/voxtype/config.toml");
    }

    #[test]
    fn a_dangling_user_config_link_is_used_instead_of_the_system_config() {
        let dir = tempfile::tempdir().unwrap();
        let system = dir.path().join("etc/config.toml");
        std::fs::create_dir_all(system.parent().unwrap()).unwrap();
        std::fs::write(&system, "[hotkey]\nkey = \"F12\"\n").unwrap();
        let user = dir.path().join("config.toml");

        // No user config at all: the system config is the fallback.
        assert_eq!(
            Config::resolve_existing_in(Some(user.clone()), system.clone()),
            Some(system.clone())
        );

        // A link to a file that is missing is still the user's config.
        std::os::unix::fs::symlink(dir.path().join("unmounted/config.toml"), &user).unwrap();
        assert_eq!(
            Config::resolve_existing_in(Some(user.clone()), system.clone()),
            Some(user)
        );
    }

    #[test]
    fn runtime_dir_prefers_xdg_and_falls_back_to_per_user_temp_dir() {
        assert_eq!(
            Config::runtime_dir_from(Some("/run/user/1000".to_string())),
            PathBuf::from("/run/user/1000/voxtype")
        );
        // On macOS, not a hardcoded /tmp/voxtype: that is shared by every
        // account on the Mac.
        #[cfg(target_os = "macos")]
        assert_eq!(
            Config::runtime_dir_from(None),
            std::env::temp_dir().join("voxtype")
        );
        // On Linux, the fallback namespace is private to the effective uid.
        #[cfg(not(target_os = "macos"))]
        assert_eq!(
            Config::runtime_dir_from(None),
            PathBuf::from(format!("/tmp/voxtype-{}", unsafe { libc::geteuid() }))
        );
    }

    #[cfg(unix)]
    #[test]
    fn ensure_runtime_dir_creates_a_private_directory() {
        use std::os::unix::fs::PermissionsExt;

        let parent = tempfile::tempdir().unwrap();
        let runtime = parent.path().join("runtime");
        Config::ensure_runtime_dir_at(&runtime).unwrap();

        let metadata = std::fs::metadata(runtime).unwrap();
        assert!(metadata.is_dir());
        assert_eq!(metadata.permissions().mode() & 0o777, 0o700);
    }

    #[cfg(unix)]
    #[test]
    fn ensure_runtime_dir_creates_missing_parents() {
        use std::os::unix::fs::PermissionsExt;

        let parent = tempfile::tempdir().unwrap();
        let runtime = parent.path().join("missing/session/voxtype");
        Config::ensure_runtime_dir_at(&runtime).unwrap();

        assert_eq!(
            std::fs::metadata(runtime).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }

    #[cfg(unix)]
    #[test]
    fn ensure_runtime_dir_tightens_existing_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let parent = tempfile::tempdir().unwrap();
        let runtime = parent.path().join("runtime");
        std::fs::create_dir(&runtime).unwrap();
        std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o755)).unwrap();

        Config::ensure_runtime_dir_at(&runtime).unwrap();
        assert_eq!(
            std::fs::metadata(runtime).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }

    #[cfg(unix)]
    #[test]
    fn ensure_runtime_dir_rejects_symlinks() {
        let parent = tempfile::tempdir().unwrap();
        let target = parent.path().join("target");
        let runtime = parent.path().join("runtime");
        std::fs::create_dir(&target).unwrap();
        std::os::unix::fs::symlink(target, &runtime).unwrap();

        assert!(Config::ensure_runtime_dir_at(&runtime).is_err());
    }

    #[test]
    fn xdg_dir_resolution() {
        // Mutates $HOME / $XDG_CONFIG_HOME, like the other env tests here.
        let prev_home = std::env::var_os("HOME");
        let prev_xdg = std::env::var_os("XDG_CONFIG_HOME");
        std::env::remove_var("XDG_CONFIG_HOME");
        let tmp = tempfile::tempdir().unwrap();
        std::env::set_var("HOME", tmp.path());
        let xdg = tmp.path().join(".config/voxtype");
        let legacy = tmp.path().join("Library/Application Support/voxtype");
        let resolve = || Config::xdg_dir("XDG_CONFIG_HOME", ".config", Some(legacy.clone()));

        // Fresh install: XDG path, even before it exists.
        assert_eq!(resolve(), Some(xdg.clone()));
        // Only the legacy dir exists (upgrade): keep it, do not orphan config.
        std::fs::create_dir_all(&legacy).unwrap();
        assert_eq!(resolve(), Some(legacy.clone()));
        // Once the XDG dir exists too, it wins.
        std::fs::create_dir_all(&xdg).unwrap();
        assert_eq!(resolve(), Some(xdg));
        // Explicit absolute XDG_CONFIG_HOME overrides everything.
        std::env::set_var("XDG_CONFIG_HOME", "/tmp/voxtype-xdg-abs");
        assert_eq!(
            Config::config_dir(),
            Some(PathBuf::from("/tmp/voxtype-xdg-abs/voxtype"))
        );

        match prev_xdg {
            Some(v) => std::env::set_var("XDG_CONFIG_HOME", v),
            None => std::env::remove_var("XDG_CONFIG_HOME"),
        }
        match prev_home {
            Some(v) => std::env::set_var("HOME", v),
            None => std::env::remove_var("HOME"),
        }
    }

    #[test]
    fn set_model_for_switches_engine_and_fills_missing_sections() {
        let mut config = Config::default();
        assert!(config.moonshine.is_none());
        config.set_model_for(TranscriptionEngine::Moonshine, "tiny");
        assert_eq!(config.engine, TranscriptionEngine::Moonshine);
        assert_eq!(config.model_name(), "tiny");

        config.parakeet = Some(crate::config::ParakeetConfig {
            model: "parakeet-tdt-0.6b-v2".to_string(),
            model_type: Some(crate::config::ParakeetModelType::Tdt),
            ..Default::default()
        });
        config.set_model_for(TranscriptionEngine::Parakeet, "parakeet-tdt-0.6b-v2");
        assert!(config.parakeet.as_ref().unwrap().model_type.is_some());
        // A different model's architecture is auto-detected, not inherited.
        config.set_model_for(TranscriptionEngine::Parakeet, "parakeet-tdt-0.6b-v3");
        assert!(config.parakeet.as_ref().unwrap().model_type.is_none());
    }

    // --- The language of the text, for cleanup (#696) ----------------------

    /// What the English-only stages ask of a language tag.
    fn is_english(language: Option<&str>) -> bool {
        language.and_then(|l| l.split(['-', '_']).next()) == Some("en")
    }

    const ENGINES: [TranscriptionEngine; 13] = [
        TranscriptionEngine::Whisper,
        TranscriptionEngine::Parakeet,
        TranscriptionEngine::Moonshine,
        TranscriptionEngine::SenseVoice,
        TranscriptionEngine::Paraformer,
        TranscriptionEngine::Dolphin,
        TranscriptionEngine::Omnilingual,
        TranscriptionEngine::Cohere,
        TranscriptionEngine::Gguf,
        TranscriptionEngine::TinyAsr,
        TranscriptionEngine::OpenVino,
        TranscriptionEngine::Soniox,
        TranscriptionEngine::Deepgram,
    ];

    /// `engine` active with `model`, every other setting at its default.
    fn config_for(engine: TranscriptionEngine, model: &str) -> Config {
        let mut config = Config::default();
        config.set_model_for(engine, model);
        config
    }

    /// `config_for` with the engine's own language key set, for the engines
    /// that have one.
    fn with_engine_language(mut config: Config, language: &str) -> Config {
        match config.engine {
            TranscriptionEngine::Whisper => {
                config.whisper.language = crate::config::LanguageConfig::Single(language.into())
            }
            TranscriptionEngine::Cohere => {
                config.cohere.as_mut().unwrap().language = language.into()
            }
            TranscriptionEngine::Gguf => config.gguf.as_mut().unwrap().language = language.into(),
            TranscriptionEngine::TinyAsr => {
                config.tinyasr.as_mut().unwrap().language =
                    crate::config::LanguageConfig::Single(language.into())
            }
            TranscriptionEngine::SenseVoice => {
                config.sensevoice.as_mut().unwrap().language = language.into()
            }
            TranscriptionEngine::OpenVino => {
                config.openvino.as_mut().unwrap().language = language.into()
            }
            TranscriptionEngine::Deepgram => {
                config
                    .deepgram
                    .get_or_insert_with(Default::default)
                    .language = language.into()
            }
            other => panic!("{} has no language key", other.name()),
        }
        config
    }

    fn declaring(mut config: Config, language: &str) -> Config {
        config.text.language = language.into();
        config
    }

    /// Every model the registry lists for `engine`, plus what it cannot
    /// know: a path and a name nobody registered.
    fn models_of(engine: TranscriptionEngine) -> Vec<String> {
        let mut models: Vec<String> = crate::model_catalog::model_catalog(engine.name())
            .into_iter()
            .map(str::to_string)
            .collect();
        models.push("/srv/models/custom".to_string());
        models.push("somebody-elses-model".to_string());
        if engine == TranscriptionEngine::Soniox {
            models.push("stt-rt-v4".to_string());
        }
        models
    }

    /// `active_language` as it was before text cleanup had its own
    /// resolution: the one answer every caller used, kept here so the tests
    /// below can show exactly which configurations now answer differently.
    fn language_before(config: &Config) -> Option<&str> {
        let code = match config.engine {
            TranscriptionEngine::Whisper => match &config.whisper.language {
                crate::config::LanguageConfig::Single(code) => code.as_str(),
                crate::config::LanguageConfig::Multiple(_) => return None,
            },
            TranscriptionEngine::Cohere => config.cohere.as_ref().map(|c| c.language.as_str())?,
            TranscriptionEngine::Gguf => config.gguf.as_ref().map(|g| g.language.as_str())?,
            TranscriptionEngine::TinyAsr => match &config.tinyasr.as_ref()?.language {
                crate::config::LanguageConfig::Single(code) => code.as_str(),
                crate::config::LanguageConfig::Multiple(_) => return None,
            },
            TranscriptionEngine::SenseVoice => {
                config.sensevoice.as_ref().map(|s| s.language.as_str())?
            }
            _ => return None,
        };
        match code {
            "" | "auto" => None,
            other => Some(other),
        }
    }

    /// Engine language settings worth trying for `engine`: its default, and
    /// the ones that mean something different.
    fn engine_settings(engine: TranscriptionEngine, model: &str) -> Vec<Config> {
        let base = config_for(engine, model);
        let mut configs = vec![base.clone()];
        let codes: &[&str] = match engine {
            TranscriptionEngine::Whisper => &["auto", "", "en", "en-US", "fr", "pt", "de"],
            TranscriptionEngine::Cohere => &["en", "fr", "de"],
            TranscriptionEngine::Gguf => &["auto", "en", "en-US", "ja", "ru"],
            TranscriptionEngine::TinyAsr => &["auto", "en", "ru", "sr-Latn"],
            TranscriptionEngine::SenseVoice => &["auto", "en", "zh", "yue"],
            TranscriptionEngine::OpenVino => &["auto", "en", "fr", "pt"],
            TranscriptionEngine::Deepgram => &["auto", "multi", "en", "en-US", "fr"],
            _ => &[],
        };
        configs.extend(
            codes
                .iter()
                .map(|code| with_engine_language(base.clone(), code)),
        );
        if engine == TranscriptionEngine::Whisper {
            for set in [vec!["en", "fr"], vec!["fr", "de"], vec!["en"]] {
                let mut config = base.clone();
                config.whisper.language = crate::config::LanguageConfig::Multiple(
                    set.into_iter().map(str::to_string).collect(),
                );
                configs.push(config.clone());
                config.whisper.mode = Some(crate::config::WhisperMode::Remote);
                configs.push(config);
            }
            let mut remote = with_engine_language(base.clone(), "auto");
            remote.whisper.mode = Some(crate::config::WhisperMode::Remote);
            configs.push(remote);
        }
        if engine == TranscriptionEngine::Soniox {
            for hints in [vec![], vec!["en"], vec!["hu"], vec!["en", "de"]] {
                let mut config = base.clone();
                config.soniox.as_mut().unwrap().language_hints =
                    hints.into_iter().map(str::to_string).collect();
                configs.push(config);
            }
        }
        configs
    }

    /// The models that count as English with nothing set anywhere, engine by
    /// engine. This list is the whole of change (1): adding a model to it is
    /// a decision, so it is spelled out rather than derived.
    const ENGLISH_ONLY: &[(TranscriptionEngine, &[&str])] = &[
        (
            TranscriptionEngine::Whisper,
            &["tiny.en", "base.en", "small.en", "medium.en"],
        ),
        (
            TranscriptionEngine::Gguf,
            &[
                "moonshine-streaming-small-Q8_0.gguf",
                "paraformer-en-Q8_0.gguf",
                "moonshine-tiny-Q8_0.gguf",
                "moonshine-base-Q8_0.gguf",
            ],
        ),
        #[cfg(feature = "openvino-whisper")]
        (
            TranscriptionEngine::OpenVino,
            &[
                "tiny.en-int4",
                "tiny.en-int8",
                "tiny.en-fp16",
                "base.en-int4",
                "base.en-int8",
                "base.en-fp16",
                "small.en-int4",
                "small.en-int8",
                "small.en-fp16",
                "medium.en-int4",
                "medium.en-int8",
                "medium.en-fp16",
            ],
        ),
    ];

    fn english_only(engine: TranscriptionEngine, model: &str) -> bool {
        ENGLISH_ONLY
            .iter()
            .any(|(e, models)| *e == engine && models.contains(&model))
    }

    /// The engine's language key on automatic detection, where it has one.
    fn on_automatic(config: Config) -> Config {
        match config.engine {
            TranscriptionEngine::Whisper
            | TranscriptionEngine::Gguf
            | TranscriptionEngine::TinyAsr
            | TranscriptionEngine::SenseVoice
            | TranscriptionEngine::OpenVino
            | TranscriptionEngine::Deepgram => with_engine_language(config, "auto"),
            // Cohere has no automatic setting; the rest have no key.
            _ => config,
        }
    }

    #[test]
    fn an_english_only_model_counts_as_english_with_nothing_set() {
        for engine in ENGINES {
            for model in models_of(engine) {
                let config = on_automatic(config_for(engine, &model));
                let expected = english_only(engine, &model);
                assert_eq!(
                    config.model_language() == Some("en"),
                    expected,
                    "{} / {model}",
                    engine.name()
                );
                if engine == TranscriptionEngine::Cohere {
                    // Always has a language of its own (default en).
                    assert_eq!(config.text_language(), Some("en"));
                    continue;
                }
                assert_eq!(
                    is_english(config.text_language()),
                    expected,
                    "{} / {model}",
                    engine.name()
                );
                if expected {
                    assert_eq!(
                        config.text_language_source(),
                        Some(("en", TextLanguageSource::Model))
                    );
                }
            }
        }
        // Every name in the list is a real catalog entry, so a rename in the
        // registry cannot quietly empty it.
        for (engine, models) in ENGLISH_ONLY {
            let catalog = crate::model_catalog::model_catalog(engine.name());
            for model in *models {
                assert!(catalog.contains(model), "{} / {model}", engine.name());
            }
        }
    }

    /// The other names a registry model answers to, and the models that only
    /// write some other language.
    #[test]
    fn model_language_follows_the_registry_not_the_spelling() {
        let language = |engine, model: &str| config_for(engine, model).model_language();
        use TranscriptionEngine::*;

        // Directory names and short names of the same checkpoint agree.
        assert_eq!(language(Moonshine, "moonshine-base"), Some("en"));
        assert_eq!(language(Moonshine, "moonshine-tiny"), Some("en"));
        assert_eq!(language(Paraformer, "en"), Some("en"));
        assert_eq!(language(OpenVino, "base.en"), Some("en"));
        assert_eq!(
            language(OpenVino, "openvino-whisper-base.en-int8-ov"),
            Some("en")
        );

        // One language, and it is not English.
        assert_eq!(language(Moonshine, "base-ja"), Some("ja"));
        assert_eq!(language(Moonshine, "base-zh"), Some("zh"));
        assert_eq!(language(Moonshine, "tiny-ko"), Some("ko"));
        assert_eq!(language(Moonshine, "tiny-ar"), Some("ar"));
        assert_eq!(language(Gguf, "moonshine-base-ja-Q8_0.gguf"), Some("ja"));
        assert_eq!(language(Gguf, "gigaam-v3-e2e-rnnt-Q8_0.gguf"), Some("ru"));

        // Multilingual, whatever the name suggests.
        for (engine, model) in [
            (Whisper, "large-v3-turbo"),
            (Parakeet, "parakeet-tdt-0.6b-v3"),
            (Parakeet, "parakeet-tdt-0.6b-v3-Q8_0.gguf"),
            (Parakeet, "parakeet-ultra-Q8_0.gguf"),
            (Paraformer, "paraformer-zh"),
            (SenseVoice, "sensevoice-small"),
            (Dolphin, "dolphin-base"),
            (Omnilingual, "omnilingual-300m"),
            (Gguf, "Qwen3-ASR-0.6B-Q8_0.gguf"),
            (Gguf, "nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf"),
            (Gguf, "SenseVoiceSmall-Q8_0.gguf"),
            (OpenVino, "large-v3-int8"),
            (OpenVino, "base-int8"),
            (Cohere, "cohere-transcribe-03-2026-Q4_K_M.gguf"),
            (Soniox, "stt-rt-v4"),
        ] {
            assert_eq!(language(engine, model), None, "{model}");
        }

        // Nothing is read out of a name the registry does not hold: a path
        // to a file called like an English model, an English-looking name
        // nobody registered, a distil export.
        for (engine, model) in [
            (Whisper, "/models/ggml-base.en.bin"),
            (Whisper, "ggml-base.en.bin"),
            (Whisper, "distil-small.en"),
            (Parakeet, "/models/parakeet-tdt-0.6b-v2"),
            (Parakeet, "parakeet-tdt-0.6b-v2-custom"),
            (Parakeet, "my-parakeet-en-model"),
            (Moonshine, "/models/moonshine-base"),
            (Paraformer, "/models/paraformer-en"),
            (Gguf, "/models/moonshine-streaming-small-Q8_0.gguf"),
            (OpenVino, "/models/openvino-whisper-base.en-int8-ov"),
            (OpenVino, "distil-large-v3-int8"),
        ] {
            assert_eq!(language(engine, model), None, "{model}");
        }

        // A remote Whisper server runs its own model; ours says nothing.
        let mut remote = config_for(Whisper, "base.en");
        remote.whisper.mode = Some(crate::config::WhisperMode::Remote);
        assert_eq!(remote.model_language(), None);
        let mut cli = config_for(Whisper, "base.en");
        cli.whisper.mode = Some(crate::config::WhisperMode::Cli);
        assert_eq!(cli.model_language(), Some("en"));
    }

    /// With nothing declared, the language text cleanup sees is what it saw
    /// before, for every engine, model and engine language setting, with two
    /// exceptions and no others: a single-language model on automatic
    /// detection now has its language, and the OpenVINO engine's language
    /// key now counts as Whisper's always did.
    #[test]
    fn nothing_declared_changes_only_single_language_models_and_openvino() {
        let mut checked = 0;
        for engine in ENGINES {
            for model in models_of(engine) {
                for config in engine_settings(engine, &model) {
                    assert_eq!(config.text.language, "auto");
                    let before = language_before(&config);
                    let now = config.text_language();
                    let context = format!("{} / {model} / {config:?}", engine.name());
                    checked += 1;

                    if engine == TranscriptionEngine::OpenVino {
                        let own = config.openvino.as_ref().unwrap().language.as_str();
                        let expected = match own {
                            "auto" => config.model_language(),
                            code => Some(code),
                        };
                        assert_eq!(now, expected, "{context}");
                        assert_eq!(before, None, "{context}");
                        continue;
                    }
                    // Deepgram is newer than the resolution `before` models,
                    // so it has no old answer: its own language is the answer,
                    // and "auto" or "multi" pin none.
                    if engine == TranscriptionEngine::Deepgram {
                        let own = config.deepgram.as_ref().unwrap().language.as_str();
                        let expected = match own {
                            "auto" | "multi" => config.model_language(),
                            code => Some(code),
                        };
                        assert_eq!(now, expected, "{context}");
                        continue;
                    }
                    match before {
                        // An engine language that was set is still the answer.
                        Some(code) => assert_eq!(now, Some(code), "{context}"),
                        None => {
                            let allowed = match &config.whisper.language {
                                crate::config::LanguageConfig::Multiple(set)
                                    if engine == TranscriptionEngine::Whisper =>
                                {
                                    config
                                        .model_language()
                                        .filter(|code| set.iter().any(|allowed| allowed == code))
                                }
                                _ => config.model_language(),
                            };
                            assert_eq!(now, allowed, "{context}");
                        }
                    }
                    // The engine's own answer is untouched everywhere.
                    assert_eq!(config.active_language(), before, "{context}");
                }
            }
        }
        assert!(checked > 300, "{checked} configurations");
    }

    /// A config with no `[deepgram]` table runs on `DeepgramConfig`'s
    /// defaults, so its language is the default one, as for the model.
    #[test]
    fn deepgram_without_a_table_reports_the_default_language() {
        let config = Config {
            engine: TranscriptionEngine::Deepgram,
            deepgram: None,
            ..Config::default()
        };
        assert_eq!(
            config.active_language(),
            Some(crate::config::DEEPGRAM_DEFAULT_LANGUAGE)
        );
        assert_eq!(config.model_name(), crate::config::DEEPGRAM_DEFAULT_MODEL);
    }

    /// The multilingual defaults, spelled out: automatic detection and
    /// nothing declared is still "unknown", so LARD stays off.
    #[test]
    fn a_multilingual_model_on_automatic_is_still_unknown() {
        use TranscriptionEngine::*;
        for (engine, model) in [
            (Whisper, "large-v3-turbo"),
            (Parakeet, "parakeet-tdt-0.6b-v3"),
            (Parakeet, "parakeet-ultra-Q8_0.gguf"),
            (SenseVoice, "sensevoice-small"),
            (Paraformer, "paraformer-zh"),
            (Dolphin, "dolphin-base"),
            (Omnilingual, "omnilingual-300m"),
            (Gguf, "Qwen3-ASR-0.6B-Q8_0.gguf"),
            (OpenVino, "large-v3-int8"),
            (Soniox, "stt-rt-v4"),
        ] {
            let config = on_automatic(config_for(engine, model));
            assert_eq!(config.text_language(), None, "{model}");
            assert_eq!(config.text_language_conflict(), None);
        }
    }

    #[test]
    fn a_declared_language_fills_in_for_automatic_detection() {
        for engine in ENGINES {
            if engine == TranscriptionEngine::Cohere {
                continue; // no automatic setting to fill in for
            }
            for model in models_of(engine) {
                let config = on_automatic(config_for(engine, &model));
                if config.model_language().is_some() {
                    continue;
                }
                for declared in ["en", "en-US", "en_GB", "pt-BR", "fr"] {
                    let config = declaring(config.clone(), declared);
                    let context = format!("{} / {model} / {declared}", engine.name());
                    // Soniox's default hints are hu and en.
                    let hinted_out =
                        engine == TranscriptionEngine::Soniox && !declared.starts_with("en");
                    if hinted_out {
                        assert_eq!(config.text_language(), None, "{context}");
                        assert!(config.text_language_conflict().is_some(), "{context}");
                        continue;
                    }
                    assert_eq!(
                        config.text_language_source(),
                        Some((declared, TextLanguageSource::Declared)),
                        "{context}"
                    );
                    assert_eq!(config.text_language_conflict(), None, "{context}");
                    // The declaration is about text: the engine still hears
                    // nothing about it.
                    assert_eq!(config.active_language(), None, "{context}");
                }
                for nothing in ["auto", "", "english", "e", "en us"] {
                    let config = declaring(config.clone(), nothing);
                    assert_eq!(config.text_language(), None, "{model} / {nothing:?}");
                }
            }
        }
    }

    /// Precedence, case by case: the engine's language, then a
    /// single-language model, then the declaration.
    #[test]
    fn engine_language_wins_then_the_model_then_the_declaration() {
        use TextLanguageSource::{Declared, Engine, Model};
        use TranscriptionEngine::*;
        let resolve = |config: &Config| {
            config
                .text_language_source()
                .map(|(code, source)| (code.to_string(), source))
        };
        let is = |code: &str, source| Some((code.to_string(), source));

        // 1. A set engine language beats a declaration that disagrees.
        for (engine, model, engine_language) in [
            (Whisper, "large-v3-turbo", "fr"),
            (Cohere, "cohere-transcribe-03-2026-Q4_K_M.gguf", "de"),
            (Gguf, "Qwen3-ASR-0.6B-Q8_0.gguf", "ja"),
            (SenseVoice, "sensevoice-small", "zh"),
            (OpenVino, "large-v3-int8", "pt"),
        ] {
            let config = declaring(
                with_engine_language(config_for(engine, model), engine_language),
                "en",
            );
            assert_eq!(resolve(&config), is(engine_language, Engine), "{model}");
            let conflict = config.text_language_conflict().expect("a contradiction");
            assert!(
                conflict.contains(&format!("treats dictation as {engine_language}")),
                "{conflict}"
            );
            assert!(
                conflict.contains(config.engine_language_key()),
                "{conflict}"
            );
        }
        // ...and one that agrees is nothing to report.
        let agreed = declaring(
            with_engine_language(config_for(Whisper, "large-v3-turbo"), "en"),
            "en-US",
        );
        assert_eq!(resolve(&agreed), is("en", Engine));
        assert_eq!(agreed.text_language_conflict(), None);

        // 2. A set engine language beats the model too: `.en` with French
        //    set is treated as before, as French.
        let config = with_engine_language(config_for(Whisper, "base.en"), "fr");
        assert_eq!(resolve(&config), is("fr", Engine));

        // 3. A single-language model beats the declaration.
        let config = declaring(config_for(Parakeet, "parakeet-tdt-0.6b-v2"), "fr");
        assert_eq!(resolve(&config), is("en", Model));
        assert!(config
            .text_language_conflict()
            .unwrap()
            .contains("parakeet-tdt-0.6b-v2 only writes en"));
        let config = declaring(config_for(Moonshine, "base-ja"), "en");
        assert_eq!(resolve(&config), is("ja", Model));
        let config = declaring(
            with_engine_language(config_for(Gguf, "gigaam-v3-e2e-rnnt-Q8_0.gguf"), "auto"),
            "en",
        );
        assert_eq!(resolve(&config), is("ru", Model));

        // 4. Otherwise the declaration.
        let config = declaring(config_for(Parakeet, "parakeet-tdt-0.6b-v3"), "en");
        assert_eq!(resolve(&config), is("en", Declared));

        // 5. A detection set that leaves the candidate out makes it unknown,
        //    whether the candidate is declared or the model's.
        let whisper_set = |model: &str, set: &[&str]| {
            let mut config = config_for(Whisper, model);
            config.whisper.language = crate::config::LanguageConfig::Multiple(
                set.iter().map(|code| code.to_string()).collect(),
            );
            config
        };
        assert_eq!(
            resolve(&declaring(whisper_set("large-v3", &["en", "fr"]), "en")),
            is("en", Declared)
        );
        assert_eq!(
            resolve(&declaring(whisper_set("large-v3", &["en", "fr"]), "en-GB")),
            is("en-GB", Declared)
        );
        let excluded = declaring(whisper_set("large-v3", &["fr", "de"]), "en");
        assert_eq!(resolve(&excluded), None);
        assert!(excluded
            .text_language_conflict()
            .unwrap()
            .contains("whisper.language limits detection"));
        assert_eq!(
            resolve(&whisper_set("base.en", &["en", "fr"])),
            is("en", Model)
        );
        assert_eq!(resolve(&whisper_set("base.en", &["fr", "de"])), None);

        let soniox = |hints: &[&str]| {
            let mut config = config_for(Soniox, "stt-rt-v4");
            config.soniox.as_mut().unwrap().language_hints =
                hints.iter().map(|code| code.to_string()).collect();
            declaring(config, "en")
        };
        assert_eq!(resolve(&soniox(&[])), is("en", Declared));
        assert_eq!(resolve(&soniox(&["hu", "en"])), is("en", Declared));
        assert_eq!(resolve(&soniox(&["hu"])), None);
    }

    /// The guarantee behind the precedence: whatever is declared and
    /// whichever model is selected, text the engine was told to write in
    /// another language never counts as English.
    #[test]
    fn a_non_english_engine_language_is_never_english() {
        for engine in ENGINES {
            for model in models_of(engine) {
                for config in engine_settings(engine, &model) {
                    let told_other = match config.engine_language() {
                        EngineLanguage::Fixed(code) => !is_english(Some(code)),
                        EngineLanguage::OneOf(codes) => {
                            !codes.iter().any(|code| is_english(Some(code)))
                        }
                        EngineLanguage::Open => false,
                    };
                    if !told_other {
                        continue;
                    }
                    for declared in ["auto", "en", "en-US", "EN", "english"] {
                        let config = declaring(config.clone(), declared);
                        assert!(
                            !is_english(config.text_language()),
                            "{} / {model} / {declared} / {:?}",
                            engine.name(),
                            config.text_language()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn elevenlabs_streaming_active_follows_mode() {
        // A missing [elevenlabs] table runs on the defaults: realtime.
        let mut config = Config {
            engine: TranscriptionEngine::ElevenLabs,
            ..Config::default()
        };
        assert!(config.streaming_active());

        config.elevenlabs = Some(ElevenLabsConfig::default());
        assert!(config.streaming_active());

        config.elevenlabs.as_mut().unwrap().mode = ElevenLabsMode::Partials;
        assert!(config.streaming_active());

        config.elevenlabs.as_mut().unwrap().mode = ElevenLabsMode::Batch;
        assert!(!config.streaming_active());
    }

    #[test]
    fn streaming_ptt_requires_toggle_only_for_external_hotkeys() {
        for engine in [
            TranscriptionEngine::ElevenLabs,
            TranscriptionEngine::Deepgram,
        ] {
            let mut config = Config {
                engine,
                ..Config::default()
            };

            assert!(config.streaming_active(), "{engine}");
            assert!(!config.streaming_requires_toggle_activation(), "{engine}");

            config.hotkey.enabled = false;
            assert!(config.streaming_requires_toggle_activation(), "{engine}");
        }

        let mut config = Config {
            engine: TranscriptionEngine::ElevenLabs,
            elevenlabs: Some(ElevenLabsConfig {
                mode: ElevenLabsMode::Batch,
                ..ElevenLabsConfig::default()
            }),
            ..Config::default()
        };
        config.hotkey.enabled = false;
        assert!(!config.streaming_requires_toggle_activation());
    }

    #[test]
    fn elevenlabs_has_no_on_demand_model_loading() {
        let config = Config {
            engine: TranscriptionEngine::ElevenLabs,
            elevenlabs: Some(ElevenLabsConfig::default()),
            ..Config::default()
        };
        assert!(!config.on_demand_loading());
    }

    #[test]
    fn elevenlabs_names_the_model_of_its_mode() {
        let mut config = Config {
            engine: TranscriptionEngine::ElevenLabs,
            ..Config::default()
        };
        assert_eq!(config.model_name(), "scribe_v3_live");
        config.set_model_for(TranscriptionEngine::ElevenLabs, "scribe_v9_live");
        assert_eq!(config.model_name(), "scribe_v9_live");

        config.elevenlabs.as_mut().unwrap().mode = ElevenLabsMode::Batch;
        assert_eq!(config.model_name(), "scribe_v3");
        config.set_model_for(TranscriptionEngine::ElevenLabs, "scribe_v9_future");
        let elevenlabs = config.elevenlabs.as_ref().unwrap();
        assert_eq!(
            (
                elevenlabs.model.as_str(),
                elevenlabs.realtime_model.as_str()
            ),
            ("scribe_v9_future", "scribe_v9_live")
        );
    }
    /// xAI takes one language, detects with none, has one model, and runs
    /// on the defaults without an [xai] table.
    #[test]
    fn xai_language_and_model_follow_its_section() {
        let mut config = Config {
            engine: TranscriptionEngine::Xai,
            ..Config::default()
        };
        assert_eq!(config.model_name(), "grok-stt");
        assert_eq!(config.active_language(), None);
        assert!(!config.on_demand_loading());
        assert!(!config.streaming_active());
        assert_eq!(config.set_engine_language("de"), Ok("xai.language"));
        assert_eq!(config.active_language(), Some("de"));
        assert!(config.set_engine_language("de,fr").is_err());
        assert_eq!(config.set_engine_language("auto"), Ok("xai.language"));
        assert_eq!(config.active_language(), None);
    }

    /// `--language` and `VOXTYPE_LANGUAGE` reach the active engine's own
    /// key, the one `active_language` reads, for every engine that has one
    /// (#860).
    /// AssemblyAI takes one language or a set, `auto` clears it, it has one
    /// model, and it runs on the defaults without an [assemblyai] table.
    #[test]
    fn assemblyai_language_and_model_follow_its_section() {
        let mut config = Config {
            engine: TranscriptionEngine::AssemblyAi,
            ..Config::default()
        };
        assert_eq!(config.model_name(), "dictation");
        assert_eq!(config.active_language(), None);
        assert!(!config.on_demand_loading());
        assert!(!config.streaming_active());
        assert_eq!(
            config.set_engine_language("de"),
            Ok("assemblyai.language_codes")
        );
        assert_eq!(config.active_language(), Some("de"));
        assert!(config.set_engine_language("en,es").is_ok());
        assert_eq!(config.active_language(), None);
        assert!(
            matches!(config.engine_language(), EngineLanguage::OneOf(ref c) if c == &["en", "es"])
        );
        assert!(config.set_engine_language("auto").is_ok());
        assert!(matches!(config.engine_language(), EngineLanguage::Open));
    }

    #[test]
    fn a_language_override_reaches_every_engine_with_a_language_setting() {
        for engine in ENGINES {
            let mut config = Config {
                engine,
                ..Config::default()
            };
            let result = config.set_engine_language("de");
            match engine {
                TranscriptionEngine::Whisper
                | TranscriptionEngine::Cohere
                | TranscriptionEngine::Gguf
                | TranscriptionEngine::TinyAsr
                | TranscriptionEngine::SenseVoice
                | TranscriptionEngine::OpenVino
                | TranscriptionEngine::Deepgram => {
                    assert_eq!(
                        result,
                        Ok(config.engine_language_key()),
                        "{}",
                        engine.name()
                    );
                    assert_eq!(config.active_language(), Some("de"), "{}", engine.name());
                }
                TranscriptionEngine::Soniox => {
                    assert_eq!(result, Ok("soniox.language_hints"));
                    assert_eq!(config.soniox.as_ref().unwrap().language_hints, ["de"]);
                }
                _ => {
                    let why = result.unwrap_err();
                    assert!(why.contains("has no language setting"), "{why}");
                    assert_eq!(config.active_language(), None, "{}", engine.name());
                }
            }
        }
    }

    #[test]
    fn a_language_override_leaves_other_engines_alone() {
        let mut config = Config {
            engine: TranscriptionEngine::Cohere,
            ..Config::default()
        };
        config.set_engine_language("fr").unwrap();
        assert_eq!(config.cohere.as_ref().unwrap().language, "fr");
        assert_eq!(
            config.whisper.language,
            crate::config::LanguageConfig::default()
        );
    }

    #[test]
    fn values_an_engine_cannot_take_keep_the_configured_language() {
        let mut cohere = Config {
            engine: TranscriptionEngine::Cohere,
            ..Config::default()
        };
        cohere.set_engine_language("en").unwrap();
        for value in ["auto", "xx", "en,fr", "", "  "] {
            assert!(cohere.set_engine_language(value).is_err(), "{value:?}");
            assert_eq!(cohere.active_language(), Some("en"), "{value:?}");
        }

        let mut gguf = Config {
            engine: TranscriptionEngine::Gguf,
            ..Config::default()
        };
        let before = gguf.gguf.clone().unwrap_or_default().language;
        assert!(gguf.set_engine_language("en,fr").is_err());
        assert_eq!(gguf.gguf.unwrap_or_default().language, before);
    }

    #[test]
    fn streaming_ptt_requires_toggle_for_modifier_hotkeys() {
        let mut config = Config {
            engine: TranscriptionEngine::ElevenLabs,
            ..Config::default()
        };
        config.hotkey.enabled = true;
        config.hotkey.key = "SCROLLLOCK".to_string();
        config.hotkey.modifiers.clear();
        assert!(!config.streaming_requires_toggle_activation());

        // Modifier as main key (e.g. Right Ctrl / Left Ctrl)
        config.hotkey.key = "RIGHTCTRL".to_string();
        assert!(config.streaming_requires_toggle_activation());

        // Modifier as an additional hotkey (e.g. split keyboard INSERT + laptop RIGHTALT)
        config.hotkey.key = "INSERT".to_string();
        config.hotkey.additional_keys = vec!["RIGHTALT".to_string()];
        assert!(config.streaming_requires_toggle_activation());

        // Non-modifier additional keys keep push-to-talk
        config.hotkey.additional_keys = vec!["F13".to_string()];
        assert!(!config.streaming_requires_toggle_activation());

        // Modifier chord (e.g. Ctrl+Space)
        config.hotkey.key = "SPACE".to_string();
        config.hotkey.additional_keys.clear();
        config.hotkey.modifiers = vec!["LEFTCTRL".to_string()];
        assert!(config.streaming_requires_toggle_activation());
    }

    #[test]
    fn whisper_takes_a_set_and_soniox_reads_one_as_hints() {
        let mut whisper = Config::default();
        whisper.set_engine_language("en, fr").unwrap();
        assert_eq!(
            whisper.whisper.language,
            crate::config::LanguageConfig::Multiple(vec!["en".into(), "fr".into()])
        );
        whisper.set_engine_language("auto").unwrap();
        assert!(whisper.whisper.language.is_auto());

        let mut soniox = Config {
            engine: TranscriptionEngine::Soniox,
            ..Config::default()
        };
        soniox.set_engine_language("en,de").unwrap();
        assert_eq!(soniox.soniox.as_ref().unwrap().language_hints, ["en", "de"]);
        soniox.set_engine_language("auto").unwrap();
        assert!(soniox.soniox.as_ref().unwrap().language_hints.is_empty());
    }

    #[test]
    fn eager_mut_seeded_preserves_legacy_whisper_fields() {
        let mut config = Config::default();
        config.whisper.eager_processing = true;
        config.whisper.eager_chunk_secs = 3.5;

        config.eager_mut_seeded().chunk_secs = 4.0;
        assert!(config.eager_enabled());
        assert_eq!(config.eager_chunk_secs(), 4.0);
    }

    #[test]
    fn unload_after_idle_secs_supports_inference_and_top_level_alias() {
        assert_eq!(Config::default().unload_after_idle_secs(), 0);

        let top_level =
            crate::config::parse::parse_config_with_defaults("unload_after_idle_secs = 900\n")
                .unwrap();
        assert_eq!(top_level.unload_after_idle_secs(), 900);

        let inference = crate::config::parse::parse_config_with_defaults(
            "[inference]\nunload_after_idle_secs = 300\n",
        )
        .unwrap();
        assert_eq!(inference.unload_after_idle_secs(), 300);

        let both = crate::config::parse::parse_config_with_defaults(
            "unload_after_idle_secs = 900\n[inference]\nunload_after_idle_secs = 120\n",
        )
        .unwrap();
        assert_eq!(both.unload_after_idle_secs(), 120);

        let explicit_disable = crate::config::parse::parse_config_with_defaults(
            "unload_after_idle_secs = 900\n[inference]\nunload_after_idle_secs = 0\n",
        )
        .unwrap();
        assert_eq!(explicit_disable.unload_after_idle_secs(), 0);
    }

    #[test]
    fn sentence_mode_needs_a_loaded_local_model() {
        let sentences = |edit: &dyn Fn(&mut Config)| {
            let mut config = Config {
                streaming: Some(crate::config::StreamingConfig {
                    sentence_mode: true,
                    ..Default::default()
                }),
                ..Config::default()
            };
            edit(&mut config);
            config.sentence_streaming().is_some()
        };
        assert!(sentences(&|_| {}));
        assert!(sentences(&|c| c.engine = TranscriptionEngine::Parakeet));
        assert!(sentences(&|c| c.engine = TranscriptionEngine::TinyAsr));
        assert!(!sentences(&|c| c.streaming = None));
        assert!(!sentences(&|c| c.streaming = Some(Default::default())));
        assert!(!sentences(&|c| c.engine = TranscriptionEngine::Soniox));
        assert!(!sentences(&|c| c.whisper.on_demand_loading = true));
        assert!(!sentences(&|c| c.whisper.gpu_isolation = true));
        // It replaces the sliding window, but not an engine's own streaming.
        assert!(sentences(&|c| {
            c.engine = TranscriptionEngine::Cohere;
            c.cohere.get_or_insert_with(Default::default).streaming = true;
        }));
        let parakeet = |mode| {
            sentences(&|c| {
                c.engine = TranscriptionEngine::Parakeet;
                c.parakeet.get_or_insert_with(Default::default).streaming = mode;
            })
        };
        assert!(parakeet(crate::config::ParakeetStreamingMode::Window));
        assert!(!parakeet(crate::config::ParakeetStreamingMode::Native));
        assert!(!sentences(&|c| {
            c.engine = TranscriptionEngine::TinyAsr;
            c.tinyasr.get_or_insert_with(Default::default).streaming = true;
        }));
        assert!(!sentences(
            &|c| c.whisper.mode = Some(crate::config::WhisperMode::Remote)
        ));
    }

    /// Push-to-talk becomes toggle only when every recording is live.
    #[test]
    fn a_live_profile_leaves_other_recordings_alone() {
        let mut config = Config::default();
        config.streaming = Some(crate::config::StreamingConfig {
            sentence_mode: true,
            ..Default::default()
        });
        assert!(config.streaming_active());
        config.streaming.as_mut().unwrap().profile = Some("live".to_string());
        assert!(!config.streaming_active());
        assert!(config.sentence_streaming().is_some());
    }
}
