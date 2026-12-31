//! The local and cloud dictation setups (1.4.0).
//!
//! The user configures one local setup and one cloud setup, and a flipper,
//! `[dictation] source`, picks the one plain dictation uses:
//!
//! ```toml
//! engine = "whisper"           # the legacy key, still read
//!
//! [dictation]
//! source = "local"             # "local" or "cloud"
//! local_engine = "whisper"     # its settings stay in [whisper], [parakeet], ...
//! cloud_engine = "soniox"      # a cloud engine, or "remote" for Whisper's remote mode
//! ```
//!
//! A profile can pin a setup or an engine with `engine = "local" | "cloud" |
//! <engine>`, and set its own model, language and streaming (#519).
//!
//! Resolution, highest first: a profile's engine, then `source` picking
//! `local_engine` or `cloud_engine`, then the legacy `engine` key. A config
//! with no `[dictation]` table resolves to exactly the engine it always did.
//!
//! Audio never crosses to the cloud by accident: a source with no engine of
//! its own never falls back to the other one. Cloud with nothing configured
//! keeps dictating locally, and local with nothing configured runs local
//! Whisper, which asks for a model rather than sending audio anywhere.

use serde::{Deserialize, Serialize};

use super::{Config, EngineLocation, TranscriptionEngine, WhisperMode};

/// Which setup plain dictation uses: the Local/Cloud flipper.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Deserialize,
    Serialize,
    strum::Display,
    strum::EnumString,
    strum::IntoStaticStr,
    strum::EnumIter,
)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase", ascii_case_insensitive)]
pub enum DictationSource {
    /// A model on this machine.
    Local,
    /// A provider's service: audio leaves the machine.
    Cloud,
}

impl DictationSource {
    /// Every value `dictation.source` and `--source` take.
    pub const NAMES: &'static [&'static str] = &["local", "cloud"];

    pub fn name(self) -> &'static str {
        self.into()
    }

    /// The label settings surfaces show.
    pub fn label(self) -> &'static str {
        match self {
            DictationSource::Local => "Local",
            DictationSource::Cloud => "Cloud",
        }
    }

    /// The config key that names this source's engine.
    pub fn engine_key(self) -> &'static str {
        match self {
            DictationSource::Local => "dictation.local_engine",
            DictationSource::Cloud => "dictation.cloud_engine",
        }
    }

    fn of(location: EngineLocation) -> Self {
        match location {
            EngineLocation::Local => DictationSource::Local,
            EngineLocation::Cloud => DictationSource::Cloud,
        }
    }
}

/// The engine a setup runs: a transcription engine, or Whisper's
/// OpenAI-compatible remote mode, which counts as cloud because the audio
/// goes to a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupEngine {
    Engine(TranscriptionEngine),
    /// `[whisper] mode = "remote"`, named `remote` in `cloud_engine`.
    Remote,
}

impl SetupEngine {
    /// The name `cloud_engine` uses for Whisper's remote mode.
    pub const REMOTE: &'static str = "remote";

    /// Parse an engine name as the setup keys write it: an engine's
    /// canonical name, or `remote`.
    pub fn parse(name: &str) -> Option<Self> {
        let name = name.trim();
        if name.eq_ignore_ascii_case(Self::REMOTE) {
            return Some(SetupEngine::Remote);
        }
        name.parse::<TranscriptionEngine>()
            .ok()
            .map(SetupEngine::Engine)
    }

    pub fn name(self) -> &'static str {
        match self {
            SetupEngine::Engine(engine) => engine.name(),
            SetupEngine::Remote => Self::REMOTE,
        }
    }

    /// The source this engine belongs to.
    pub fn source(self) -> DictationSource {
        match self {
            SetupEngine::Engine(engine) => DictationSource::of(engine.info().location),
            SetupEngine::Remote => DictationSource::Cloud,
        }
    }

    /// The transcription engine that runs it.
    pub fn engine(self) -> TranscriptionEngine {
        match self {
            SetupEngine::Engine(engine) => engine,
            SetupEngine::Remote => TranscriptionEngine::Whisper,
        }
    }

    /// Name for people.
    pub fn display_name(self) -> &'static str {
        match self {
            SetupEngine::Engine(engine) => engine.info().display_name,
            SetupEngine::Remote => "Remote (OpenAI-compatible)",
        }
    }
}

/// Every engine `local_engine` accepts, in declaration order.
pub fn local_engine_names() -> Vec<&'static str> {
    use strum::IntoEnumIterator;
    TranscriptionEngine::iter()
        .filter(|e| e.info().location == EngineLocation::Local)
        .map(TranscriptionEngine::name)
        .collect()
}

/// Every engine `cloud_engine` accepts: the cloud engines, then `remote`.
pub fn cloud_engine_names() -> Vec<&'static str> {
    use strum::IntoEnumIterator;
    TranscriptionEngine::iter()
        .filter(|e| e.info().location == EngineLocation::Cloud)
        .map(TranscriptionEngine::name)
        .chain(std::iter::once(SetupEngine::REMOTE))
        .collect()
}

/// Check that `name` is an engine of `source`, for the setup keys, their
/// flags and their environment variables.
pub fn validate_setup_engine(source: DictationSource, name: &str) -> Result<SetupEngine, String> {
    let names = match source {
        DictationSource::Local => local_engine_names(),
        DictationSource::Cloud => cloud_engine_names(),
    };
    let Some(engine) = SetupEngine::parse(name) else {
        return Err(format!(
            "Unknown engine '{name}' for {}. Valid: {}",
            source.engine_key(),
            names.join(", ")
        ));
    };
    if engine.source() != source {
        return Err(format!(
            "'{name}' is a {} engine, so it cannot be the {} engine. Valid for {}: {}",
            engine.source().name(),
            source.name(),
            source.engine_key(),
            names.join(", ")
        ));
    }
    Ok(engine)
}

/// The `[dictation]` table.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct DictationConfig {
    /// The flipper. Unset means the source of the legacy `engine` key, so a
    /// config written before 1.4.0 keeps dictating where it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<DictationSource>,

    /// The local setup's engine. Its settings stay in its own table.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_engine: Option<String>,

    /// The cloud setup's engine: a cloud engine, or `remote` for Whisper's
    /// OpenAI-compatible remote mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_engine: Option<String>,

    /// When true and dictating with any cloud engine (ElevenLabs, Deepgram,
    /// xAI, AssemblyAI, Soniox, Voxtype Cloud, or Whisper remote), transient
    /// cloud failures (network errors, timeouts, 408/429/5xx) fall back to
    /// `local_engine` (defaulting to local Whisper when unset). The local
    /// model loads lazily on the first outage.
    #[serde(default)]
    pub local_fallback: bool,

    /// When `local_fallback` (or `[whisper] remote_fallback`) is enabled and
    /// the cloud provider returns an empty transcript for non-empty audio,
    /// retry the recording with the local fallback engine.
    #[serde(default)]
    pub fallback_on_empty: bool,

    /// The Whisper mode the local setup runs when it is Whisper: the file's
    /// mode, except that remote (the cloud setup's) means local. Recorded by
    /// [`Config::resolve_dictation`] so switching to the remote cloud setup
    /// and back does not lose `mode = "cli"`.
    #[serde(skip)]
    whisper_local_mode: Option<WhisperMode>,
}

impl DictationConfig {
    fn engine_name(&self, source: DictationSource) -> Option<&str> {
        match source {
            DictationSource::Local => self.local_engine.as_deref(),
            DictationSource::Cloud => self.cloud_engine.as_deref(),
        }
        .map(str::trim)
        .filter(|name| !name.is_empty())
    }

    fn engine_slot(&mut self, source: DictationSource) -> &mut Option<String> {
        match source {
            DictationSource::Local => &mut self.local_engine,
            DictationSource::Cloud => &mut self.cloud_engine,
        }
    }
}

/// What a profile's `engine` names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileEngine {
    /// `local` or `cloud`: that setup, with its own engine and settings.
    Source(DictationSource),
    /// One engine, whatever the flipper says.
    Engine(SetupEngine),
}

impl ProfileEngine {
    pub fn parse(name: &str) -> Result<Self, String> {
        if let Ok(source) = name.trim().parse::<DictationSource>() {
            return Ok(ProfileEngine::Source(source));
        }
        SetupEngine::parse(name)
            .map(ProfileEngine::Engine)
            .ok_or_else(|| {
                format!(
                "Unknown engine '{name}'. A profile's engine is local, cloud, or one of: {}, {}",
                TranscriptionEngine::names_csv(),
                SetupEngine::REMOTE
            )
            })
    }
}

/// Warn once per process about a setup key naming the wrong kind of engine.
/// The daemon resolves its config more than once, and the log needs one line.
fn warn_once(message: String) {
    static WARNED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let mut warned = WARNED.lock().unwrap_or_else(|e| e.into_inner());
    if !warned.contains(&message) {
        tracing::warn!("{message}");
        warned.push(message);
    }
}

impl Config {
    /// The setup engine the `engine` key and `[whisper] mode` describe.
    pub fn legacy_setup_engine(&self) -> SetupEngine {
        if self.engine == TranscriptionEngine::Whisper
            && self.whisper.effective_mode() == WhisperMode::Remote
        {
            SetupEngine::Remote
        } else {
            SetupEngine::Engine(self.engine)
        }
    }

    /// The source plain dictation uses: `[dictation] source`, or the
    /// source of the legacy `engine` key when that is unset.
    pub fn dictation_source(&self) -> DictationSource {
        self.dictation
            .source
            .unwrap_or_else(|| self.legacy_setup_engine().source())
    }

    /// The engine configured for `source`, or `None` when that source has
    /// none. An invalid name is warned about and treated as unset.
    ///
    /// After [`Self::resolve_dictation`] has run, an unset key has been
    /// filled from the legacy `engine` key when that engine belongs to the
    /// source; before it, the legacy key is consulted here directly.
    pub fn setup_engine(&self, source: DictationSource) -> Option<SetupEngine> {
        if let Some(name) = self.dictation.engine_name(source) {
            return match validate_setup_engine(source, name) {
                Ok(engine) => Some(engine),
                Err(why) => {
                    warn_once(format!("{why}; ignoring it"));
                    None
                }
            };
        }
        let legacy = self.legacy_setup_engine();
        (legacy.source() == source).then_some(legacy)
    }

    /// Whether `source` has an engine of its own.
    pub fn setup_configured(&self, source: DictationSource) -> bool {
        self.setup_engine(source).is_some()
    }

    /// Whether the active engine is a cloud engine with local fallback enabled.
    pub fn cloud_fallback_enabled(&self) -> bool {
        let is_cloud = self.legacy_setup_engine().source() == DictationSource::Cloud;
        if !is_cloud {
            return false;
        }
        self.dictation.local_fallback
            || (self.engine == TranscriptionEngine::Whisper
                && self.whisper.effective_mode() == WhisperMode::Remote
                && self.whisper.remote_fallback)
    }

    /// Build a non-streaming local `Config` for cloud fallback, using
    /// `[dictation] local_engine` when configured or local Whisper otherwise.
    pub fn local_fallback_config(&self) -> Config {
        let mut local = self.clone();
        let target = self
            .setup_engine(DictationSource::Local)
            .unwrap_or(SetupEngine::Engine(TranscriptionEngine::Whisper));
        local.apply_setup_engine(target);
        local.dictation.source = Some(DictationSource::Local);
        local.dictation.local_fallback = false;
        local.dictation.fallback_on_empty = false;
        local.whisper.remote_fallback = false;
        local.whisper.streaming = false;
        if let Some(ref mut parakeet) = local.parakeet {
            parakeet.streaming = super::ParakeetStreamingMode::Off;
        }
        if let Some(ref mut cohere) = local.cohere {
            cohere.streaming = false;
        }
        if let Some(ref mut gguf) = local.gguf {
            gguf.streaming = false;
        }
        if let Some(ref mut openvino) = local.openvino {
            openvino.streaming = false;
        }
        if let Some(ref mut vc) = local.voxtype_cloud {
            vc.bridge = false;
        }
        local
    }

    /// Point `engine` (and Whisper's mode) at `setup`, so every code path
    /// that reads the active engine runs it.
    pub fn apply_setup_engine(&mut self, setup: SetupEngine) {
        self.engine = setup.engine();
        match setup {
            SetupEngine::Remote => {
                self.whisper.mode = Some(WhisperMode::Remote);
                self.whisper.backend = None;
            }
            SetupEngine::Engine(TranscriptionEngine::Whisper) => {
                if self.whisper.effective_mode() == WhisperMode::Remote {
                    self.whisper.mode = Some(self.dictation.whisper_local_mode.unwrap_or_default());
                    self.whisper.backend = None;
                }
            }
            SetupEngine::Engine(_) => {}
        }
    }

    /// Resolve which engine plain dictation runs, once the file, the
    /// environment and the flags have been read. Fills an unset
    /// `local_engine` or `cloud_engine` from the legacy `engine` key (in
    /// memory only), then points `engine` at the active source's engine.
    ///
    /// A config without `[dictation]` keeps its engine untouched. Safe to
    /// call again after a flag changes a setup key.
    pub fn resolve_dictation(&mut self) {
        let legacy = self.legacy_setup_engine();
        if self.dictation.whisper_local_mode.is_none() {
            self.dictation.whisper_local_mode = Some(match self.whisper.effective_mode() {
                WhisperMode::Remote => WhisperMode::Local,
                mode => mode,
            });
        }
        let source = self.dictation_source();
        let slot = self.dictation.engine_slot(legacy.source());
        if slot.as_deref().is_none_or(|name| name.trim().is_empty()) {
            *slot = Some(legacy.name().to_string());
        }
        match self.setup_engine(source) {
            Some(setup) => self.apply_setup_engine(setup),
            // Local with nothing local configured: local Whisper, which asks
            // for a model, rather than the cloud engine the key names.
            None if source == DictationSource::Local => {
                self.apply_setup_engine(SetupEngine::Engine(TranscriptionEngine::Whisper))
            }
            // Cloud with nothing configured keeps dictating locally. The
            // daemon and `status` say the cloud is not set up.
            None => {}
        }
    }

    /// Make `engine` the one plain dictation runs: `--engine` and
    /// `VOXTYPE_ENGINE`. It becomes its source's engine and the source
    /// follows it, so the flag wins over the file's flipper.
    pub fn select_engine(&mut self, engine: TranscriptionEngine) {
        let setup = if engine == TranscriptionEngine::Whisper
            && self.engine == TranscriptionEngine::Whisper
            && self.whisper.effective_mode() == WhisperMode::Remote
        {
            SetupEngine::Remote
        } else {
            SetupEngine::Engine(engine)
        };
        let source = setup.source();
        *self.dictation.engine_slot(source) = Some(setup.name().to_string());
        self.dictation.source = Some(source);
        self.apply_setup_engine(setup);
    }

    /// Set the flipper, re-resolving the active engine.
    pub fn set_dictation_source(&mut self, source: DictationSource) {
        self.dictation.source = Some(source);
        self.resolve_dictation();
    }

    /// Set a source's engine (validated), re-resolving the active engine.
    pub fn set_setup_engine(&mut self, source: DictationSource, name: &str) -> Result<(), String> {
        let engine = validate_setup_engine(source, name)?;
        *self.dictation.engine_slot(source) = Some(engine.name().to_string());
        self.resolve_dictation();
        Ok(())
    }

    /// The config `source`'s setup runs with. `Err` for a cloud setup that
    /// has no engine, with what to do about it. A local setup with no
    /// engine runs local Whisper, which reports its missing model itself.
    pub fn for_source(&self, source: DictationSource) -> Result<Config, String> {
        let setup = match self.setup_engine(source) {
            Some(setup) => setup,
            None if source == DictationSource::Local => {
                SetupEngine::Engine(TranscriptionEngine::Whisper)
            }
            None => return Err(cloud_not_configured()),
        };
        let mut config = self.clone();
        config.dictation.source = Some(source);
        config.apply_setup_engine(setup);
        Ok(config)
    }

    /// The config a recording with profile `name` runs with: `Ok(None)`
    /// when the profile changes nothing about transcription, so the
    /// current setup serves it. `Err` names what is wrong: an unknown
    /// profile or engine, or a cloud profile with no cloud set up.
    ///
    /// Engine first (`local`/`cloud` take that setup with its own settings;
    /// an engine name takes that engine). A `model` alone selects the engine
    /// that owns it, as `--model` does. Then `language` and `streaming`,
    /// which are warned about and skipped on an engine that has no such
    /// setting rather than failing the recording.
    pub fn for_profile(&self, name: &str) -> Result<Option<Config>, String> {
        let profile = self
            .get_profile(name)
            .ok_or_else(|| format!("Unknown profile '{name}'"))?;
        if !profile.changes_transcription() {
            return Ok(None);
        }
        let mut config = match profile.engine.as_deref() {
            Some(engine) => match ProfileEngine::parse(engine)
                .map_err(|why| format!("Profile '{name}': {why}"))?
            {
                ProfileEngine::Source(source) => self
                    .for_source(source)
                    .map_err(|why| format!("Profile '{name}' uses the cloud: {why}"))?,
                ProfileEngine::Engine(setup) => {
                    let mut config = self.clone();
                    config.apply_setup_engine(setup);
                    config
                }
            },
            None => self.clone(),
        };

        if let Some(model) = profile.model.as_deref().map(str::trim) {
            let owner = crate::model_catalog::resolve_model(model).and_then(|resolved| {
                resolved
                    .engine
                    .parse::<TranscriptionEngine>()
                    .ok()
                    .map(|engine| (engine, resolved.model))
            });
            match owner {
                // A model alone picks the engine that owns it.
                Some((engine, resolved)) if profile.engine.is_none() => {
                    config.apply_setup_engine(SetupEngine::Engine(engine));
                    config.set_model_for(engine, &resolved);
                }
                _ if config.legacy_setup_engine() == SetupEngine::Remote => {
                    config.whisper.remote_model = Some(model.to_string());
                }
                _ => {
                    let engine = config.engine;
                    config.set_model_for(engine, model);
                }
            }
        }

        if let Some(language) = profile.language.as_deref() {
            config.apply_language_override(language, &format!("profile '{name}' language"));
        }

        if let Some(on) = profile.streaming {
            let engine = config.engine;
            if let Err(why) = config.update_section(engine, |section| section.set_streaming(on)) {
                warn_once(format!(
                    "Profile '{name}': streaming = {on} is ignored: {} {why}",
                    engine.info().display_name
                ));
            }
        }
        Ok(Some(config))
    }
}

/// What to do when the cloud is picked with no cloud engine configured.
pub fn cloud_not_configured() -> String {
    format!(
        "No cloud engine is configured. Choose one with `voxtype configure`, or \
         `voxtype config set dictation.cloud_engine <ENGINE>` ({})",
        cloud_engine_names().join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::parse::parse_config_with_defaults;

    fn load(toml: &str) -> Config {
        let mut config = parse_config_with_defaults(toml).unwrap();
        config.resolve_dictation();
        config
    }

    /// A config written before 1.4.0 resolves to exactly the engine and
    /// Whisper mode it names, for every legacy shape.
    #[test]
    fn old_configs_keep_their_engine() {
        let whisper = load("engine = \"whisper\"\n[whisper]\nmodel = \"base.en\"\n");
        assert_eq!(whisper.engine, TranscriptionEngine::Whisper);
        assert_eq!(whisper.whisper.effective_mode(), WhisperMode::Local);
        assert_eq!(whisper.dictation_source(), DictationSource::Local);
        assert_eq!(whisper.model_name(), "base.en");

        let parakeet = load(
            "engine = \"parakeet\"\n[parakeet]\nmodel = \"parakeet-tdt-0.6b-v3\"\nstreaming = true\n",
        );
        assert_eq!(parakeet.engine, TranscriptionEngine::Parakeet);
        assert!(parakeet.parakeet.as_ref().unwrap().streaming.is_enabled());

        let remote = load(
            "[whisper]\nmode = \"remote\"\nremote_endpoint = \"http://gpu:8080\"\nmodel = \"small\"\n",
        );
        assert_eq!(remote.engine, TranscriptionEngine::Whisper);
        assert_eq!(remote.whisper.effective_mode(), WhisperMode::Remote);
        assert_eq!(remote.dictation_source(), DictationSource::Cloud);
        assert_eq!(
            remote.setup_engine(DictationSource::Cloud),
            Some(SetupEngine::Remote)
        );

        let cli = load("[whisper]\nmode = \"cli\"\n");
        assert_eq!(cli.whisper.effective_mode(), WhisperMode::Cli);

        let soniox = load("engine = \"soniox\"\n[soniox]\nmodel = \"stt-rt-v3\"\n");
        assert_eq!(soniox.engine, TranscriptionEngine::Soniox);
        assert_eq!(soniox.dictation_source(), DictationSource::Cloud);
        assert!(!soniox.setup_configured(DictationSource::Local));

        let empty = load("");
        assert_eq!(empty.engine, TranscriptionEngine::Whisper);
        assert_eq!(empty.dictation_source(), DictationSource::Local);
    }

    /// The whole shipped new-install config template loads with Parakeet Ultra
    /// Q4_K_M on the Local dictation source through the real loader.
    #[test]
    fn the_shipped_template_resolves_to_parakeet_ultra_q4_k_m() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, crate::config::DEFAULT_CONFIG).unwrap();
        let config = crate::config::load_config(Some(&path)).unwrap();
        assert_eq!(config.engine, TranscriptionEngine::Parakeet);
        assert_eq!(config.model_name(), "parakeet-ultra-Q4_K_M.gguf");
        assert_eq!(config.dictation_source(), DictationSource::Local);
    }

    #[test]
    fn the_flipper_picks_the_setup() {
        let toml = "engine = \"parakeet\"\n[parakeet]\nmodel = \"parakeet-tdt-0.6b-v3\"\n\
                    [soniox]\nmodel = \"stt-rt-v3\"\n[dictation]\ncloud_engine = \"soniox\"\n";
        let local = load(toml);
        assert_eq!(local.dictation_source(), DictationSource::Local);
        assert_eq!(local.engine, TranscriptionEngine::Parakeet);

        let cloud = load(&format!("{toml}source = \"cloud\"\n"));
        assert_eq!(cloud.engine, TranscriptionEngine::Soniox);
        // The legacy key filled in the local setup.
        assert_eq!(
            cloud.setup_engine(DictationSource::Local),
            Some(SetupEngine::Engine(TranscriptionEngine::Parakeet))
        );
        assert_eq!(
            cloud.for_source(DictationSource::Local).unwrap().engine,
            TranscriptionEngine::Parakeet
        );
    }

    #[test]
    fn local_and_remote_whisper_share_the_whisper_table() {
        let toml = "[whisper]\nmode = \"cli\"\nmodel = \"small\"\nremote_endpoint = \"http://x\"\n\
                    [dictation]\nsource = \"cloud\"\nlocal_engine = \"whisper\"\ncloud_engine = \"remote\"\n";
        let cloud = load(toml);
        assert_eq!(cloud.engine, TranscriptionEngine::Whisper);
        assert_eq!(cloud.whisper.effective_mode(), WhisperMode::Remote);
        // Back to local restores the file's cli mode, not plain local.
        let local = cloud.for_source(DictationSource::Local).unwrap();
        assert_eq!(local.whisper.effective_mode(), WhisperMode::Cli);
        assert_eq!(local.dictation_source(), DictationSource::Local);

        // A remote-mode file whose local setup is Whisper runs it locally.
        let local = load(
            "[whisper]\nmode = \"remote\"\n[dictation]\nsource = \"local\"\nlocal_engine = \"whisper\"\n",
        );
        assert_eq!(local.whisper.effective_mode(), WhisperMode::Local);
    }

    #[test]
    fn a_source_never_falls_back_to_the_other() {
        // Cloud with nothing configured: keeps the local engine.
        let cloud = load("engine = \"whisper\"\n[dictation]\nsource = \"cloud\"\n");
        assert_eq!(cloud.engine, TranscriptionEngine::Whisper);
        assert_eq!(cloud.whisper.effective_mode(), WhisperMode::Local);
        assert!(!cloud.setup_configured(DictationSource::Cloud));
        assert!(cloud.for_source(DictationSource::Cloud).is_err());

        // Local with only a cloud engine: local Whisper, not the cloud.
        let local = load("engine = \"soniox\"\n[dictation]\nsource = \"local\"\n");
        assert_eq!(local.engine, TranscriptionEngine::Whisper);
        assert_eq!(local.whisper.effective_mode(), WhisperMode::Local);
    }

    #[test]
    fn setup_keys_are_checked_against_their_source() {
        assert!(validate_setup_engine(DictationSource::Local, "parakeet").is_ok());
        assert!(validate_setup_engine(DictationSource::Cloud, "soniox").is_ok());
        assert_eq!(
            validate_setup_engine(DictationSource::Cloud, "remote"),
            Ok(SetupEngine::Remote)
        );
        let wrong = validate_setup_engine(DictationSource::Cloud, "parakeet").unwrap_err();
        assert!(wrong.contains("local engine"), "{wrong}");
        assert!(validate_setup_engine(DictationSource::Local, "soniox").is_err());
        assert!(validate_setup_engine(DictationSource::Local, "remote").is_err());
        assert!(validate_setup_engine(DictationSource::Local, "nope").is_err());

        // A wrong name in the file is ignored, not obeyed.
        let config = load(
            "engine = \"whisper\"\n[dictation]\nsource = \"cloud\"\ncloud_engine = \"parakeet\"\n",
        );
        assert_eq!(config.engine, TranscriptionEngine::Whisper);
        assert!(!config.setup_configured(DictationSource::Cloud));
    }

    #[test]
    fn engine_lists_follow_the_descriptor() {
        let local = local_engine_names();
        let cloud = cloud_engine_names();
        assert!(local.contains(&"whisper") && local.contains(&"parakeet"));
        assert!(!local.contains(&"soniox"));
        assert!(cloud.contains(&"soniox") && cloud.contains(&"remote"));
        assert!(!cloud.contains(&"whisper"));
    }

    #[test]
    fn select_engine_moves_the_flipper() {
        let mut config = load(
            "[dictation]\nsource = \"cloud\"\nlocal_engine = \"whisper\"\ncloud_engine = \"soniox\"\n",
        );
        assert_eq!(config.engine, TranscriptionEngine::Soniox);
        config.select_engine(TranscriptionEngine::Parakeet);
        assert_eq!(config.engine, TranscriptionEngine::Parakeet);
        assert_eq!(config.dictation_source(), DictationSource::Local);
        assert_eq!(config.dictation.local_engine.as_deref(), Some("parakeet"));
        assert_eq!(config.dictation.cloud_engine.as_deref(), Some("soniox"));

        config.set_dictation_source(DictationSource::Cloud);
        assert_eq!(config.engine, TranscriptionEngine::Soniox);
        assert!(config
            .set_setup_engine(DictationSource::Cloud, "parakeet")
            .is_err());
        config
            .set_setup_engine(DictationSource::Cloud, "remote")
            .unwrap();
        assert_eq!(config.legacy_setup_engine(), SetupEngine::Remote);
    }

    #[test]
    fn profiles_pick_a_setup_or_an_engine() {
        let config = load(
            r#"
engine = "parakeet"
[parakeet]
model = "parakeet-tdt-0.6b-v3"
[soniox]
model = "stt-rt-v3"
[dictation]
cloud_engine = "soniox"
[profiles.cloud]
engine = "cloud"
[profiles.cs]
engine = "whisper"
model = "medium"
language = "cs"
[profiles.en]
streaming = true
[profiles.slack]
post_process_command = "cleanup"
[profiles.bad]
engine = "nope"
"#,
        );
        assert!(config.for_profile("slack").unwrap().is_none());
        assert!(config.for_profile("missing").is_err());
        assert!(config.for_profile("bad").is_err());

        let cloud = config.for_profile("cloud").unwrap().unwrap();
        assert_eq!(cloud.engine, TranscriptionEngine::Soniox);

        let cs = config.for_profile("cs").unwrap().unwrap();
        assert_eq!(cs.engine, TranscriptionEngine::Whisper);
        assert_eq!(cs.whisper.model, "medium");
        assert_eq!(cs.active_language(), Some("cs"));
        // The base setup is untouched.
        assert_eq!(config.engine, TranscriptionEngine::Parakeet);

        let en = config.for_profile("en").unwrap().unwrap();
        assert_eq!(en.engine, TranscriptionEngine::Parakeet);
        assert!(en.parakeet.as_ref().unwrap().streaming.is_enabled());
    }

    #[test]
    fn a_cloud_profile_without_a_cloud_is_refused() {
        let config = load("[profiles.cloud]\nengine = \"cloud\"\n");
        let err = config.for_profile("cloud").unwrap_err();
        assert!(err.contains("No cloud engine"), "{err}");
        // A local profile on a cloud-flipped config takes the local setup.
        let config = load(
            "engine = \"parakeet\"\n[dictation]\nsource = \"cloud\"\ncloud_engine = \"soniox\"\n\
             [profiles.here]\nengine = \"local\"\n",
        );
        assert_eq!(config.engine, TranscriptionEngine::Soniox);
        let here = config.for_profile("here").unwrap().unwrap();
        assert_eq!(here.engine, TranscriptionEngine::Parakeet);
    }

    #[test]
    fn a_model_alone_selects_its_engine() {
        let config = load(
            "engine = \"whisper\"\n[profiles.fast]\nmodel = \"parakeet-tdt-0.6b-v3-int8\"\n\
             [profiles.big]\nmodel = \"large-v3-turbo\"\n",
        );
        let fast = config.for_profile("fast").unwrap().unwrap();
        assert_eq!(fast.engine, TranscriptionEngine::Parakeet);
        assert_eq!(fast.model_name(), "parakeet-tdt-0.6b-v3-int8");
        let big = config.for_profile("big").unwrap().unwrap();
        assert_eq!(big.engine, TranscriptionEngine::Whisper);
        assert_eq!(big.whisper.model, "large-v3-turbo");
    }

    #[test]
    fn a_profile_model_on_remote_sets_the_remote_model() {
        let config = load(
            "[whisper]\nmode = \"remote\"\n[profiles.turbo]\nengine = \"remote\"\nmodel = \"whisper-large-v3-turbo\"\n",
        );
        let turbo = config.for_profile("turbo").unwrap().unwrap();
        assert_eq!(
            turbo.whisper.remote_model.as_deref(),
            Some("whisper-large-v3-turbo")
        );
    }

    #[test]
    fn profile_engine_names_parse() {
        assert_eq!(
            ProfileEngine::parse("cloud"),
            Ok(ProfileEngine::Source(DictationSource::Cloud))
        );
        assert_eq!(
            ProfileEngine::parse("Local"),
            Ok(ProfileEngine::Source(DictationSource::Local))
        );
        assert_eq!(
            ProfileEngine::parse("remote"),
            Ok(ProfileEngine::Engine(SetupEngine::Remote))
        );
        assert!(ProfileEngine::parse("bogus").is_err());
    }
}
