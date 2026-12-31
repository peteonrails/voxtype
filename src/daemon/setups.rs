//! The daemon's dictation setups: the local one, the cloud one, and each
//! profile with an engine, model, language or streaming of its own (#519).
//!
//! `Daemon::config` is always the config of the setup the next recording
//! runs. Every other setup the daemon has used is parked here with its
//! loaded transcriber, so flipping between Local and Cloud, or pressing a
//! profile's hotkey, swaps a ready setup in instead of reloading anything.
//!
//! - A cloud setup holds no model. It is built at startup and when first
//!   used, synchronously, because building one only reads its settings.
//! - A local setup follows `on_demand_loading` as before. One that keeps
//!   its model loaded and was never loaded starts loading in the
//!   background the moment it is chosen, and the recording waits for it.
//! - At most one parked profile setup keeps its transcriber, so a profile
//!   with another local model does not pile models up in memory.
//!
//! Switching happens only between recordings. A running daemon re-reads
//! the `[dictation]` table before each recording, so `voxtype config set
//! dictation.source cloud` applies to the next dictation without a restart.

use std::sync::Arc;
use std::time::{Instant, SystemTime};

use super::{Daemon, TranscriberLoadTask};
use crate::config::{Config, DictationSource};
use crate::model_manager::ModelManager;
use crate::text::TextProcessor;
use crate::transcribe::Transcriber;

/// Which setup a config belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SetupKey {
    Source(DictationSource),
    Profile(String),
}

impl std::fmt::Display for SetupKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SetupKey::Source(source) => f.write_str(source.label()),
            SetupKey::Profile(name) => write!(f, "profile '{name}'"),
        }
    }
}

/// A setup that is not in use, with whatever it had loaded.
pub(super) struct ParkedSetup {
    key: SetupKey,
    fingerprint: String,
    config: Config,
    model_manager: Option<ModelManager>,
    transcriber_preloaded: Option<Arc<dyn Transcriber>>,
    text_processor: TextProcessor,
}

/// What the daemon tracks about its setups.
#[derive(Default)]
pub(super) struct Setups {
    /// The config plain dictation starts from: file, environment and flags,
    /// with `engine` resolved for the active source.
    base: Option<Config>,
    /// The setup `Daemon::config` holds.
    active: Option<(SetupKey, String)>,
    parked: Vec<ParkedSetup>,
    /// The active setup keeps its model loaded but has not loaded it yet.
    cold_load: Option<TranscriberLoadTask>,
    /// The config file as last read, to notice a flip made since.
    seen_mtime: Option<SystemTime>,
    /// `--source` and friends (or their variables) chose the setups, so the
    /// file's `[dictation]` table does not move them.
    pinned: bool,
    notices: crate::failure_notice::NoticeGate,
}

/// Everything about a config that decides how it transcribes. Configs of
/// one daemon differ only in their engine settings, so the whole config
/// serves, less the profile and `[dictation]` tables: editing a profile or
/// the flipper must not reload the model of a setup they leave as it was.
/// Short, and only computed when a recording starts.
fn fingerprint(config: &Config) -> String {
    let mut config = config.clone();
    config.profiles.clear();
    config.dictation = Default::default();
    toml::to_string(&config).unwrap_or_default()
}

/// Whether a setup runs a model on this machine.
fn has_local_model(config: &Config) -> bool {
    config.engine.info().local_model
        && !(config.engine == crate::config::TranscriptionEngine::Whisper
            && config.whisper.effective_mode() == crate::config::WhisperMode::Remote)
}

/// Whether a setup keeps local model weights resident in daemon memory
/// (excluding cloud engines, remote/CLI Whisper, and subprocess-isolated
/// `gpu_isolation = true` Whisper).
pub(super) fn has_resident_local_model(config: &Config) -> bool {
    config.engine.info().local_model
        && !(config.engine == crate::config::TranscriptionEngine::Whisper
            && (config.whisper.effective_mode() != crate::config::WhisperMode::Local
                || config.whisper.gpu_isolation))
}

impl Daemon {
    /// Record the config the daemon started with as the base of every
    /// setup. Call once, before the first recording.
    pub(super) fn init_setups(&mut self) {
        let base = self.config.clone();
        self.setups.pinned = self.config_path.as_deref().is_some_and(|path| {
            crate::config::load_config(Some(path)).is_ok_and(|file| {
                let setups = |c: &Config| {
                    (
                        c.dictation_source(),
                        c.setup_engine(DictationSource::Local),
                        c.setup_engine(DictationSource::Cloud),
                    )
                };
                setups(&file) != setups(&base)
            })
        });
        if self.setups.pinned {
            tracing::info!(
                "Command-line flags pin the dictation setups until restart; [dictation] \
                 changes in the config file apply after a restart"
            );
        }
        self.setups.seen_mtime = self.config_mtime();
        let key = SetupKey::Source(base.dictation_source());
        self.setups.active = Some((key, fingerprint(&base)));
        self.setups.base = Some(base);
        self.publish_dictation_status();
        tracing::info!(
            source = %self.config.dictation_source().label(),
            engine = %self.config.legacy_setup_engine().name(),
            "Dictation setup"
        );
    }

    /// Build the other source's setup at startup when it is a cloud one,
    /// so the first flip to it streams and answers at once.
    pub(super) fn warm_other_setup(&mut self) {
        let Some(base) = self.setups.base.clone() else {
            return;
        };
        let other = match base.dictation_source() {
            DictationSource::Local => DictationSource::Cloud,
            DictationSource::Cloud => DictationSource::Local,
        };
        if !base.setup_configured(other) {
            return;
        }
        let Ok(config) = base.for_source(other) else {
            return;
        };
        if has_local_model(&config) || config.on_demand_loading() {
            return;
        }
        let manager = ModelManager::for_config(&config, self.config_path.clone());
        let preloaded = build_cloud_transcriber(&config);
        let text_processor =
            TextProcessor::new_for_config(&config.text, config.text_language(), &config);
        tracing::info!(
            engine = %config.legacy_setup_engine().name(),
            "{} setup ready",
            other.label()
        );
        self.setups.parked.push(ParkedSetup {
            key: SetupKey::Source(other),
            fingerprint: fingerprint(&config),
            config,
            model_manager: Some(manager),
            transcriber_preloaded: preloaded,
            text_processor,
        });
    }

    /// Publish the setup plain dictation uses for `status --extended`, as
    /// this daemon resolved it from flags, environment and config file.
    fn publish_dictation_status(&self) {
        if self.setups.base.is_none() {
            return;
        }
        // The tray names a cloud source next to "Ready". There is no tray
        // on macOS, so the status is built only where it is shown.
        #[cfg(target_os = "linux")]
        if let Some(tray) = &self.tray {
            tray.update_dictation(&effective_dictation_status(self.plain_config()), None);
        }
        if cfg!(test) {
            return;
        }
        publish_plain(
            self.plain_config().clone(),
            Config::runtime_dir(),
            BRIDGE_WATCH_INTERVAL,
        );
    }

    /// Between recordings, take a flip made in config.toml at once, so
    /// `status --extended` reports it before the next dictation. Only a
    /// stat when nothing changed.
    pub(super) fn refresh_setups_when_idle(&mut self, idle: bool) {
        if idle && self.setups.base.is_some() {
            self.refresh_setups_from_file();
        }
    }

    /// The config of plain dictation (no profile), whatever setup the last
    /// recording left active.
    pub(super) fn plain_config(&self) -> &Config {
        self.setups.base.as_ref().unwrap_or(&self.config)
    }

    fn config_mtime(&self) -> Option<SystemTime> {
        let path = self.config_path.as_deref()?;
        std::fs::metadata(path).and_then(|m| m.modified()).ok()
    }

    /// Take a flip (or a newly named engine) from the config file, when it
    /// changed since the last look.
    fn refresh_setups_from_file(&mut self) {
        if self.setups.pinned {
            return;
        }
        let mtime = self.config_mtime();
        if mtime.is_none() || mtime == self.setups.seen_mtime {
            return;
        }
        self.setups.seen_mtime = mtime;
        let (Some(path), Some(base)) = (self.config_path.clone(), self.setups.base.as_ref()) else {
            return;
        };
        let file = match crate::config::load_config(Some(&path)) {
            Ok(file) => file,
            Err(e) => {
                tracing::warn!(
                    "Config changed but could not be read; keeping the current setups: {e}"
                );
                return;
            }
        };
        let mut next = base.clone();
        next.dictation = file.dictation.clone();
        next.profiles = file.profiles.clone();
        // An engine set up since the daemon started brings its table along.
        for source in [DictationSource::Local, DictationSource::Cloud] {
            if let Some(setup) = file.setup_engine(source) {
                let engine = setup.engine();
                if next.section(engine).is_none() {
                    copy_section(&mut next, &file, engine);
                }
                if setup == crate::config::SetupEngine::Remote {
                    next.whisper = file.whisper.clone();
                }
            }
        }
        // Re-resolve from the file's own answer for the active engine.
        if let Some(setup) = file.setup_engine(file.dictation_source()) {
            next.apply_setup_engine(setup);
        } else {
            next.resolve_dictation();
        }
        if fingerprint(&next) != fingerprint(base)
            || next.dictation_source() != base.dictation_source()
        {
            tracing::info!(
                source = %next.dictation_source().label(),
                engine = %next.legacy_setup_engine().name(),
                "Dictation setup changed in the config file"
            );
        }
        // Profiles and the setup keys are taken even when the active
        // engine stays the same.
        self.setups.base = Some(next);
        self.publish_dictation_status();
    }

    /// The setup a recording with `profile` runs, its config, and what is
    /// wrong with the profile's engine when it cannot be used.
    fn wanted_setup(&self, profile: Option<&str>) -> (SetupKey, Config, Option<String>) {
        let base = self
            .setups
            .base
            .clone()
            .unwrap_or_else(|| self.config.clone());
        let plain = SetupKey::Source(base.dictation_source());
        let Some(name) = profile else {
            return (plain, base, None);
        };
        let Some(spec) = base.get_profile(name).cloned() else {
            // Post-processing reports an unknown profile.
            return (plain, base, None);
        };
        match base.for_profile(name) {
            Ok(None) => (plain, base, None),
            Ok(Some(config)) => {
                // A profile that only names a source is that source's setup.
                let only_source = spec.model.is_none()
                    && spec.language.is_none()
                    && spec.streaming.is_none()
                    && spec
                        .engine
                        .as_deref()
                        .is_some_and(|e| e.trim().parse::<DictationSource>().is_ok());
                let key = if only_source {
                    SetupKey::Source(config.dictation_source())
                } else {
                    SetupKey::Profile(name.to_string())
                };
                (key, config, None)
            }
            Err(why) => (plain, base, Some(why)),
        }
    }

    /// Make the setup a recording with `profile` needs the active one.
    /// Call only while idle, before anything reads the config for the
    /// recording.
    pub(super) async fn select_setup_for_recording(&mut self, profile: Option<&str>) {
        if self.setups.base.is_none() {
            return;
        }
        self.refresh_setups_from_file();
        // Readiness can change without a config change (a key file added
        // or removed), so check it again as each recording starts.
        self.publish_dictation_status();
        let (key, config, problem) = self.wanted_setup(profile);
        if let Some(why) = problem {
            tracing::warn!("{why}; using the {key} setup");
            if self.setups.notices.should_notify(&why, Instant::now()) {
                super::send_notification(
                    "Voxtype: Profile engine unavailable",
                    &format!("{why}. This recording uses the {key} setup."),
                    self.config.output.notification.show_engine_icon,
                    self.config.engine,
                    &self.config.output.notification.urgency,
                )
                .await;
            }
        }
        self.notify_cloud_not_set_up(&config).await;
        let print = fingerprint(&config);
        if self
            .setups
            .active
            .as_ref()
            .is_some_and(|(k, f)| *k == key && *f == print)
        {
            // Same setup; profile edits (post-processing, output mode) and
            // the setup keys still reach the recording.
            self.config.profiles = config.profiles;
            self.config.dictation = config.dictation;
            return;
        }
        tracing::info!(
            engine = %config.legacy_setup_engine().name(),
            model = %config.model_name(),
            "Dictating with the {key} setup"
        );
        self.enter_setup(key, print, config);
    }

    /// Cloud is picked but has no engine: say once (every five minutes at
    /// most) that dictation stays local.
    async fn notify_cloud_not_set_up(&mut self, config: &Config) {
        if config.dictation_source() != DictationSource::Cloud
            || config.setup_configured(DictationSource::Cloud)
        {
            return;
        }
        if !self
            .setups
            .notices
            .should_notify("cloud-not-configured", Instant::now())
        {
            return;
        }
        tracing::warn!("Cloud is selected but no cloud engine is configured; dictating locally");
        super::send_notification(
            "Voxtype: Cloud is not set up",
            "Dictating locally until a cloud engine is chosen. Choose one in Voxtype's settings or with `voxtype configure`.",
            self.config.output.notification.show_engine_icon,
            self.config.engine,
            &self.config.output.notification.urgency,
        )
        .await;
    }

    /// Swap `config`'s setup in, parking the current one.
    fn enter_setup(&mut self, key: SetupKey, print: String, config: Config) {
        if let Some(task) = self.model_load_task.take() {
            task.abort();
        }
        if let Some((_, task)) = self.override_load_task.take() {
            task.abort();
        }
        if let Some(task) = self.whisper_prepare_task.take() {
            task.abort();
        }
        if let Some(task) = self.setups.cold_load.take() {
            task.abort();
        }
        self.override_cache = None;

        let parked = self
            .setups
            .parked
            .iter()
            .position(|p| p.key == key && p.fingerprint == print)
            .map(|i| self.setups.parked.remove(i));
        // A parked setup under this key with other settings is stale.
        self.setups.parked.retain(|p| p.key != key);

        let (model_manager, preloaded, text_processor, fresh) = match parked {
            Some(p) => (
                p.model_manager,
                p.transcriber_preloaded,
                p.text_processor,
                false,
            ),
            None => (
                Some(ModelManager::for_config(&config, self.config_path.clone())),
                None,
                TextProcessor::new_for_config(&config.text, config.text_language(), &config),
                true,
            ),
        };

        let old_config = std::mem::replace(&mut self.config, config);
        // Whether in-process Whisper is bridged is a fact about one setup.
        self.reset_whisper_bridge();
        let old_manager = std::mem::replace(&mut self.model_manager, model_manager);
        let old_preloaded = std::mem::replace(&mut self.transcriber_preloaded, preloaded);
        let old_text = std::mem::replace(&mut self.text_processor, text_processor);
        if let Some((old_key, old_print)) = self.setups.active.replace((key, print)) {
            self.park(ParkedSetup {
                key: old_key,
                fingerprint: old_print,
                config: old_config,
                model_manager: old_manager,
                transcriber_preloaded: old_preloaded,
                text_processor: old_text,
            });
        }

        if fresh && !self.config.on_demand_loading() {
            self.warm_fresh_setup();
        }
    }

    /// Keep a setup for later. Source setups always stay; of the profile
    /// setups only the newest keeps its loaded model.
    fn park(&mut self, setup: ParkedSetup) {
        if matches!(setup.key, SetupKey::Profile(_)) {
            for older in self
                .setups
                .parked
                .iter_mut()
                .filter(|p| matches!(p.key, SetupKey::Profile(_)))
            {
                if has_local_model(&older.config) {
                    older.transcriber_preloaded = None;
                    if let Some(manager) = older.model_manager.as_mut() {
                        manager.drop_loaded_models();
                    }
                }
            }
        }
        self.setups.parked.push(setup);
    }

    /// Get a setup that keeps its model loaded ready: a cloud one now, a
    /// local one in the background.
    fn warm_fresh_setup(&mut self) {
        if !has_local_model(&self.config) {
            self.transcriber_preloaded = build_cloud_transcriber(&self.config);
            return;
        }
        let config = self.config.clone();
        let config_path = self.config_path.clone();
        tracing::info!("Loading {} for this setup", config.model_name());
        self.setups.cold_load = Some(tokio::task::spawn_blocking(move || {
            if config.engine == crate::config::TranscriptionEngine::Whisper
                && !config.whisper.streaming
            {
                let mut manager = ModelManager::for_config(&config, config_path);
                manager.get_transcriber(None)
            } else {
                crate::transcribe::create_transcriber(&config).map(Arc::from)
            }
        }));
    }

    /// The active setup's model is still loading in the background.
    pub(super) fn setup_loading(&self) -> bool {
        self.setups.cold_load.is_some()
    }

    /// Wait for the active setup's background load and install it where
    /// its engine looks for it. `None` when no such load is running.
    pub(super) async fn finish_setup_load(
        &mut self,
    ) -> Option<std::result::Result<Arc<dyn Transcriber>, crate::error::TranscribeError>> {
        let task = self.setups.cold_load.take()?;
        let result = match task.await {
            Ok(result) => result,
            Err(e) => Err(crate::error::TranscribeError::InitFailed(format!(
                "model loading panicked: {e}"
            ))),
        };
        if let Ok(transcriber) = &result {
            let whisper_batch = self.config.engine == crate::config::TranscriptionEngine::Whisper
                && !self.config.whisper.streaming;
            match (whisper_batch, self.model_manager.as_mut()) {
                (true, Some(manager)) => manager.adopt_primary(transcriber.clone()),
                _ => self.transcriber_preloaded = Some(transcriber.clone()),
            }
        }
        Some(result)
    }

    /// Take the local setup the first-run download wrote to config.toml:
    /// its engine, its table and the flipper. The next recording (or the
    /// caller, when idle) switches to it.
    pub(super) fn adopt_local_setup_from_file(&mut self) {
        let path = self
            .config_path
            .clone()
            .or_else(Config::resolve_existing_path);
        let Some(file) = path.and_then(|p| crate::config::load_config(Some(&p)).ok()) else {
            tracing::warn!("The downloaded model is set up, but config.toml could not be read");
            return;
        };
        let Some(local) = file.setup_engine(DictationSource::Local) else {
            return;
        };
        let base = self.setups.base.get_or_insert_with(|| self.config.clone());
        base.dictation = file.dictation.clone();
        copy_section(base, &file, local.engine());
        base.apply_setup_engine(local);
        self.setups.seen_mtime = self.config_mtime();
        self.publish_dictation_status();
        tracing::info!(
            engine = %local.name(),
            model = %self.plain_config().model_name(),
            "Local setup ready"
        );
    }

    /// Drop cached local models held by parked setups when the daemon has been
    /// idle past `unload_after_idle_secs` (#940). Parked cloud setups stay warm.
    pub(super) fn unload_idle_parked_local_models(&mut self) -> usize {
        let mut unloaded = 0usize;
        for parked in &mut self.setups.parked {
            if !has_resident_local_model(&parked.config) {
                continue;
            }
            if parked.transcriber_preloaded.take().is_some() {
                unloaded += 1;
            }
            if let Some(manager) = parked.model_manager.as_mut() {
                unloaded += manager.drop_loaded_models();
            }
        }
        unloaded
    }

    /// The setup state when the config is replaced wholesale (a tray
    /// language change): every setup starts again from the new config.
    pub(super) fn reset_setups(&mut self) {
        if let Some(task) = self.setups.cold_load.take() {
            task.abort();
        }
        self.setups.parked.clear();
        self.reset_whisper_bridge();
        if self.setups.base.is_some() {
            let base = self.config.clone();
            self.setups.active = Some((
                SetupKey::Source(base.dictation_source()),
                fingerprint(&base),
            ));
            self.setups.base = Some(base);
        }
        self.setups.seen_mtime = self.config_mtime();
        self.publish_dictation_status();
    }
}

/// How often a published setup that the bridge routes to the cloud looks
/// for the local model: a stat and a header read.
const BRIDGE_WATCH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);

/// Counts publications, so a bridge watcher stops once its setup is stale.
static PUBLISHED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The dictation setup `plain` runs now, as published. While the download
/// bridge routes plain dictation to the cloud, that is the cloud: the
/// source and engine say so, so a Cloud/Local indicator stays truthful.
/// The configured setups are reported unchanged.
pub(crate) fn effective_dictation_status(plain: &Config) -> crate::status_json::DictationStatus {
    let mut status = crate::status_json::DictationStatus::from_config(plain);
    if crate::transcribe::bridge::routes_to_cloud(plain) {
        let cloud = plain.voxtype_cloud.clone().unwrap_or_default();
        status.source = DictationSource::Cloud.name().to_string();
        status.engine = crate::config::TranscriptionEngine::VoxtypeCloud
            .name()
            .to_string();
        status.model = cloud.model;
        status.fell_back = false;
        // The user chose: the cloud while the model downloads.
        status.needs_choice = false;
    }
    status
}

fn write_dictation_status(plain: &Config, runtime_dir: &std::path::Path) -> bool {
    let status = effective_dictation_status(plain);
    if let Err(e) = status.publish(runtime_dir) {
        tracing::debug!("Could not publish the dictation setup: {e}");
    }
    status.source == DictationSource::Cloud.name()
        && status.engine == crate::config::TranscriptionEngine::VoxtypeCloud.name()
}

/// Publish what plain dictation with `plain` does now. The bridge
/// republishes when it switches to the local model or fails to load it,
/// and while it routes to the cloud a watcher republishes as soon as the
/// model lands, between recordings, without waiting for the next one.
pub(crate) fn publish_plain(
    plain: Config,
    runtime_dir: std::path::PathBuf,
    watch_interval: std::time::Duration,
) {
    use std::sync::atomic::Ordering;
    let generation = PUBLISHED.fetch_add(1, Ordering::AcqRel) + 1;
    let bridged = write_dictation_status(&plain, &runtime_dir);

    let (listener_config, listener_dir) = (plain.clone(), runtime_dir.clone());
    crate::transcribe::bridge::set_route_listener(Some(Box::new(move || {
        write_dictation_status(&listener_config, &listener_dir);
    })));

    if bridged {
        std::thread::spawn(move || loop {
            std::thread::sleep(watch_interval);
            if PUBLISHED.load(Ordering::Acquire) != generation {
                return;
            }
            if !crate::transcribe::bridge::routes_to_cloud(&plain) {
                write_dictation_status(&plain, &runtime_dir);
                return;
            }
        });
    }
}

/// Build a cloud setup's transcriber the way the startup preload does. A
/// failure is logged; the recording that needs it reports it.
fn build_cloud_transcriber(config: &Config) -> Option<Arc<dyn Transcriber>> {
    // Remote Whisper builds a request client per recording.
    if config.engine == crate::config::TranscriptionEngine::Whisper && !config.whisper.streaming {
        return None;
    }
    match crate::transcribe::create_transcriber(config).map(Arc::<dyn Transcriber>::from) {
        Ok(t) => Some(t),
        Err(e) => {
            tracing::warn!(
                "The {} cloud setup is not ready: {e}",
                config.legacy_setup_engine().display_name()
            );
            None
        }
    }
}

/// Copy `engine`'s table from `from` into `to`.
fn copy_section(to: &mut Config, from: &Config, engine: crate::config::TranscriptionEngine) {
    use crate::config::TranscriptionEngine as E;
    match engine {
        E::Whisper => to.whisper = from.whisper.clone(),
        E::Parakeet => to.parakeet = from.parakeet.clone(),
        E::Moonshine => to.moonshine = from.moonshine.clone(),
        E::SenseVoice => to.sensevoice = from.sensevoice.clone(),
        E::Paraformer => to.paraformer = from.paraformer.clone(),
        E::Dolphin => to.dolphin = from.dolphin.clone(),
        E::Omnilingual => to.omnilingual = from.omnilingual.clone(),
        E::Cohere => to.cohere = from.cohere.clone(),
        E::Gguf => to.gguf = from.gguf.clone(),
        E::TinyAsr => to.tinyasr = from.tinyasr.clone(),
        E::OpenVino => to.openvino = from.openvino.clone(),
        E::Soniox => to.soniox = from.soniox.clone(),
        E::Deepgram => to.deepgram = from.deepgram.clone(),
        E::Xai => to.xai = from.xai.clone(),
        E::AssemblyAi => to.assemblyai = from.assemblyai.clone(),
        E::ElevenLabs => to.elevenlabs = from.elevenlabs.clone(),
        E::VoxtypeCloud => to.voxtype_cloud = from.voxtype_cloud.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved(toml: &str) -> Config {
        let mut config: Config = toml::from_str(toml).unwrap();
        config.resolve_dictation();
        config
    }

    #[test]
    fn remote_whisper_holds_no_local_model() {
        assert!(has_local_model(&resolved("")));
        assert!(!has_local_model(&resolved(
            "[whisper]\nmode = \"remote\"\nremote_endpoint = \"http://x\"\n"
        )));
        assert!(!has_local_model(&resolved("engine = \"soniox\"\n")));
    }

    #[tokio::test]
    async fn profiles_and_the_flipper_swap_setups_without_reloading() {
        let config = resolved(
            r#"
engine = "whisper"
[whisper]
on_demand_loading = true
[dictation]
cloud_engine = "remote"
[profiles.cloud]
engine = "cloud"
[profiles.cs]
language = "cs"
[profiles.slack]
post_process_command = "cat"
"#,
        );
        let mut daemon = Daemon::new(config, None);
        daemon.init_setups();
        let local = SetupKey::Source(DictationSource::Local);
        assert_eq!(daemon.setups.active.as_ref().unwrap().0, local);

        // A post-processing profile keeps the plain setup.
        daemon.select_setup_for_recording(Some("slack")).await;
        assert_eq!(daemon.setups.active.as_ref().unwrap().0, local);

        // A profile naming only a source is that source's setup.
        daemon.select_setup_for_recording(Some("cloud")).await;
        assert_eq!(
            daemon.setups.active.as_ref().unwrap().0,
            SetupKey::Source(DictationSource::Cloud)
        );
        assert_eq!(
            daemon.config.whisper.effective_mode(),
            crate::config::WhisperMode::Remote
        );

        daemon.select_setup_for_recording(Some("cs")).await;
        assert_eq!(
            daemon.setups.active.as_ref().unwrap().0,
            SetupKey::Profile("cs".into())
        );
        assert_eq!(daemon.config.active_language(), Some("cs"));

        // Back to plain dictation reuses the parked local setup.
        daemon.select_setup_for_recording(None).await;
        assert_eq!(daemon.setups.active.as_ref().unwrap().0, local);
        assert_eq!(
            daemon.config.whisper.effective_mode(),
            crate::config::WhisperMode::Local
        );
        assert_eq!(daemon.setups.parked.len(), 2);
    }

    #[tokio::test]
    async fn a_flip_in_the_file_applies_to_the_next_recording() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "[whisper]\non_demand_loading = true\nremote_endpoint = \"http://x\"\n\
             [dictation]\nsource = \"local\"\ncloud_engine = \"remote\"\n",
        )
        .unwrap();
        let config = crate::config::load_config(Some(&path)).unwrap();
        let mut daemon = Daemon::new(config, Some(path.clone()));
        daemon.init_setups();
        assert!(!daemon.setups.pinned);

        std::fs::write(
            &path,
            "[whisper]\non_demand_loading = true\nremote_endpoint = \"http://x\"\n\
             [dictation]\nsource = \"cloud\"\ncloud_engine = \"remote\"\n",
        )
        .unwrap();
        // Make sure the mtime moves even on coarse filesystems.
        let later = SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(later)
            .unwrap();
        daemon.select_setup_for_recording(None).await;
        assert_eq!(
            daemon.setups.active.as_ref().unwrap().0,
            SetupKey::Source(DictationSource::Cloud)
        );
    }

    /// A profile edit changes no setup, so nothing reloads, but the new
    /// profile still reaches post-processing.
    #[tokio::test]
    async fn profile_edits_reload_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[whisper]\non_demand_loading = true\n").unwrap();
        let config = crate::config::load_config(Some(&path)).unwrap();
        let mut daemon = Daemon::new(config, Some(path.clone()));
        daemon.init_setups();
        let before = daemon.setups.active.clone().unwrap();
        std::fs::write(
            &path,
            "[whisper]\non_demand_loading = true\n[profiles.slack]\npost_process_command = \"cat\"\n",
        )
        .unwrap();
        let later = SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(later)
            .unwrap();
        daemon.select_setup_for_recording(None).await;
        assert_eq!(daemon.setups.active.clone().unwrap(), before);
        assert!(daemon.setups.parked.is_empty());
        assert!(daemon.config.get_profile("slack").is_some());
    }

    #[test]
    fn flags_that_chose_the_setup_pin_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "[dictation]\nsource = \"local\"\ncloud_engine = \"remote\"\n",
        )
        .unwrap();
        let mut config = crate::config::load_config(Some(&path)).unwrap();
        config.set_dictation_source(DictationSource::Cloud); // as --source cloud
        let mut daemon = Daemon::new(config, Some(path));
        daemon.init_setups();
        assert!(daemon.setups.pinned);
    }

    /// The daemon's published setup tells the truth while the download
    /// bridge covers a missing model: cloud until the model lands (noticed
    /// between recordings), local once it does, cloud again if the bridge
    /// could not load it. One test, since the route is process-wide.
    #[test]
    fn the_published_setup_follows_the_bridge() {
        use crate::status_json::DictationStatus;
        let runtime = tempfile::tempdir().unwrap();
        let models = tempfile::tempdir().unwrap();
        let model = models.path().join("ggml-downloading.bin");
        let plain = resolved(&format!(
            "engine = \"whisper\"\n[whisper]\nmodel = \"{}\"\n[voxtype-cloud]\nbridge = true\n",
            model.display()
        ));
        let read = || DictationStatus::read_live(runtime.path()).expect("published");
        crate::transcribe::bridge::set_route_for_test(None);

        publish_plain(
            plain.clone(),
            runtime.path().to_path_buf(),
            std::time::Duration::from_millis(20),
        );
        let bridged = read();
        assert_eq!(
            (bridged.source.as_str(), bridged.engine.as_str()),
            ("cloud", "voxtype-cloud")
        );
        assert_eq!(bridged.model, "whisper-large-v3-turbo");
        assert_eq!(
            bridged.local_engine.as_deref(),
            Some("whisper"),
            "configured setups unchanged"
        );
        assert!(!bridged.fell_back && !bridged.needs_choice);

        // The download finishes between recordings: republished as local.
        std::fs::write(&model, b"weights").unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while read().source != "local" {
            assert!(
                std::time::Instant::now() < deadline,
                "not republished after the model landed"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(read().engine, "whisper");

        // The bridge then fails to load it: the listener republishes cloud.
        crate::transcribe::bridge::set_route_for_test(Some(false));
        assert_eq!(read().engine, "voxtype-cloud");
        // And it loads after all.
        crate::transcribe::bridge::set_route_for_test(Some(true));
        assert_eq!(read().source, "local");

        // Without the bridge a missing model never reads as the cloud.
        crate::transcribe::bridge::set_route_for_test(None);
        crate::transcribe::bridge::set_route_listener(None);
        std::fs::remove_file(&model).unwrap();
        let mut off = plain.clone();
        off.voxtype_cloud.as_mut().unwrap().bridge = false;
        let status = effective_dictation_status(&off);
        assert_eq!(
            (status.source.as_str(), status.engine.as_str()),
            ("local", "whisper")
        );
    }
}
