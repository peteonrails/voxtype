//! The download bridge: dictate through Voxtype Cloud while the local model
//! is still downloading, then switch to the local model once it is on disk.
//!
//! Only with `[voxtype-cloud] bridge = true`, which the first-run "Use the
//! cloud" choice sets: audio never goes to the cloud by surprise. Each
//! switch is announced with a desktop notification and written to
//! `$XDG_RUNTIME_DIR/voxtype/dictation-source` (`cloud` or `local`) for
//! status surfaces, so the user always knows where their audio goes.
//!
//! The check runs at the start of each recording ([`Transcriber::prepare`])
//! and again before transcribing, and costs a stat and a header read. Once
//! the local model has loaded, the bridge stays local.

use super::{RuntimeMetadata, StreamingTranscriber, Transcriber};
use crate::config::{Config, DictationSource, SetupEngine, TranscriptionEngine, WhisperMode};
use crate::error::TranscribeError;
use crate::model_catalog::{model_health_in, ModelHealth};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Runtime file naming where dictation currently goes.
pub const SOURCE_FILE: &str = "dictation-source";

/// What the bridge tells the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeEvent {
    /// First dictation through the cloud while `model` downloads.
    UsingCloud { model: String },
    /// `model` is on disk and loaded; dictation is local from now on.
    SwitchedToLocal { model: String },
    /// `model` is on disk but failed to load; the cloud stays in use.
    LocalFailed { model: String, error: String },
}

impl BridgeEvent {
    pub fn title_and_body(&self) -> (String, String) {
        match self {
            BridgeEvent::UsingCloud { model } => (
                "Voxtype: dictating through the cloud".into(),
                format!(
                    "Your local model ({model}) is still downloading, so this dictation was sent to \
                     Voxtype Cloud. Voxtype switches to the local model when the download finishes."
                ),
            ),
            BridgeEvent::SwitchedToLocal { model } => (
                "Voxtype: now dictating locally".into(),
                format!("{model} is ready. Dictation now stays on this computer."),
            ),
            BridgeEvent::LocalFailed { model, error } => (
                "Voxtype: local model failed to load".into(),
                format!("{model} could not be loaded ({error}). Dictation still goes to Voxtype Cloud."),
            ),
        }
    }
}

type Ready = dyn Fn(&Config) -> bool + Send + Sync;
type Build = dyn Fn(&Config) -> Result<Box<dyn Transcriber>, TranscribeError> + Send + Sync;
type Announce = dyn Fn(&BridgeEvent) + Send + Sync;

pub struct BridgeTranscriber {
    cloud: Box<dyn Transcriber>,
    local_config: Config,
    local: Mutex<Option<Arc<dyn Transcriber>>>,
    ready: Box<Ready>,
    build_local: Box<Build>,
    announce: Box<Announce>,
    announced_cloud: AtomicBool,
    last_failure: Mutex<Option<String>>,
    vocabulary: Mutex<Vec<String>>,
}

/// Whether the bridge applies: `[voxtype-cloud] bridge = true`, the active
/// engine is the plain local setup's own engine and runs a local model, and
/// that model is not usable on disk yet.
///
/// A profile or `--model` override that names another engine never reaches
/// the cloud this way: its missing model is reported instead.
pub fn should_bridge(config: &Config) -> bool {
    covers(config) && !local_model_ready(config)
}

/// Whether the bridge is on for `config`'s engine, whatever is on disk.
pub fn covers(config: &Config) -> bool {
    config.voxtype_cloud.as_ref().is_some_and(|c| c.bridge)
        && is_plain_local_engine(config)
        && runs_local_model(config)
}

// What this process's bridge last did, so the daemon can publish where
// plain dictation goes. Set only by bridges built for the daemon
// ([`BridgeTranscriber::for_config`]).
const ROUTE_UNKNOWN: u8 = 0;
const ROUTE_CLOUD: u8 = 1;
const ROUTE_LOCAL: u8 = 2;
const ROUTE_LOCAL_FAILED: u8 = 3;
static ROUTE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(ROUTE_UNKNOWN);
type RouteListener = Box<dyn Fn() + Send>;
static ROUTE_LISTENER: Mutex<Option<RouteListener>> = Mutex::new(None);

fn set_route(route: u8) {
    if ROUTE.swap(route, Ordering::AcqRel) != route {
        if let Some(listener) = ROUTE_LISTENER
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            listener();
        }
    }
}

/// Where the bridge last sent dictation, for tests that cannot build a
/// real bridge (it posts desktop notifications).
#[cfg(test)]
pub(crate) fn set_route_for_test(local: Option<bool>) {
    set_route(match local {
        None => ROUTE_UNKNOWN,
        Some(false) => ROUTE_LOCAL_FAILED,
        Some(true) => ROUTE_LOCAL,
    });
}

/// Called whenever the bridge changes where dictation goes: the daemon
/// republishes its dictation setup from it. Replaces any earlier listener.
pub fn set_route_listener(listener: Option<RouteListener>) {
    *ROUTE_LISTENER.lock().unwrap_or_else(|p| p.into_inner()) = listener;
}

/// Whether plain dictation with `config` goes to the cloud now: the bridge
/// covers its engine and either has not switched to the local model yet
/// (it is still missing) or tried and could not load it.
pub fn routes_to_cloud(config: &Config) -> bool {
    covers(config)
        && match ROUTE.load(Ordering::Acquire) {
            ROUTE_LOCAL_FAILED => true,
            ROUTE_LOCAL => false,
            _ => !local_model_ready(config),
        }
}

/// The active engine is the one the plain local setup names.
fn is_plain_local_engine(config: &Config) -> bool {
    matches!(
        config.setup_engine(DictationSource::Local),
        Some(SetupEngine::Engine(engine)) if engine == config.engine
    )
}

fn runs_local_model(config: &Config) -> bool {
    config.engine.info().local_model
        && !(config.engine == TranscriptionEngine::Whisper
            && config.whisper.effective_mode() == WhisperMode::Remote)
}

/// Whether the active engine's model is on disk and intact, by the same
/// test `voxtype doctor` uses: an explicit path exists, or the catalog
/// entry is present with the right size and header. A download still in
/// progress is missing or the wrong size, so it is not ready.
pub fn local_model_ready(config: &Config) -> bool {
    local_model_ready_in(config, &Config::models_dir())
}

pub fn local_model_ready_in(config: &Config, models_dir: &Path) -> bool {
    let engine = config.engine.name();
    let model = config.model_name();
    if model.contains('/') {
        return PathBuf::from(model).exists();
    }
    if engine == "whisper" && model.ends_with(".bin") {
        return models_dir.join(model).exists();
    }
    model_health_in(models_dir, engine, model) == ModelHealth::Present
}

/// Record where dictation goes, for status surfaces. Best effort.
pub fn write_source(source: &str) {
    let dir = Config::runtime_dir();
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::write(dir.join(SOURCE_FILE), format!("{source}\n"));
    }
}

impl BridgeTranscriber {
    /// The bridge the daemon uses: the real readiness test, the transcriber
    /// factory for the local side, desktop notifications.
    pub fn for_config(config: &Config, cloud: Box<dyn Transcriber>) -> Self {
        set_route(ROUTE_CLOUD);
        Self::new(
            config.clone(),
            cloud,
            Box::new(local_model_ready),
            Box::new(super::create_engine_transcriber),
            Box::new(|event: &BridgeEvent| {
                let (title, body) = event.title_and_body();
                tracing::info!("{title}: {body}");
                crate::notification::send_sync(&title, &body);
                match event {
                    BridgeEvent::SwitchedToLocal { .. } => {
                        write_source("local");
                        set_route(ROUTE_LOCAL);
                    }
                    BridgeEvent::UsingCloud { .. } => write_source("cloud"),
                    BridgeEvent::LocalFailed { .. } => {
                        write_source("cloud");
                        set_route(ROUTE_LOCAL_FAILED);
                    }
                }
            }),
        )
    }

    pub fn new(
        local_config: Config,
        cloud: Box<dyn Transcriber>,
        ready: Box<Ready>,
        build_local: Box<Build>,
        announce: Box<Announce>,
    ) -> Self {
        Self {
            cloud,
            local_config,
            local: Mutex::new(None),
            ready,
            build_local,
            announce,
            announced_cloud: AtomicBool::new(false),
            last_failure: Mutex::new(None),
            vocabulary: Mutex::new(Vec::new()),
        }
    }

    fn model(&self) -> String {
        self.local_config.model_name().to_string()
    }

    /// The local transcriber once its model is on disk and has loaded.
    fn local(&self) -> Option<Arc<dyn Transcriber>> {
        let mut local = self.local.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(existing) = local.as_ref() {
            return Some(existing.clone());
        }
        if !(self.ready)(&self.local_config) {
            return None;
        }
        match (self.build_local)(&self.local_config) {
            Ok(built) => {
                let built: Arc<dyn Transcriber> = Arc::from(built);
                built.set_vocabulary(&self.vocabulary.lock().unwrap_or_else(|p| p.into_inner()));
                *local = Some(built.clone());
                (self.announce)(&BridgeEvent::SwitchedToLocal {
                    model: self.model(),
                });
                Some(built)
            }
            Err(e) => {
                let error = e.to_string();
                let mut last = self.last_failure.lock().unwrap_or_else(|p| p.into_inner());
                if last.as_deref() != Some(error.as_str()) {
                    (self.announce)(&BridgeEvent::LocalFailed {
                        model: self.model(),
                        error: error.clone(),
                    });
                    *last = Some(error);
                }
                None
            }
        }
    }

    /// Whether dictation is local now.
    pub fn is_local(&self) -> bool {
        self.local
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some()
    }
}

impl Transcriber for BridgeTranscriber {
    fn transcribe(&self, samples: &[f32]) -> Result<String, TranscribeError> {
        if let Some(local) = self.local() {
            return local.transcribe(samples);
        }
        if !self.announced_cloud.swap(true, Ordering::AcqRel) {
            (self.announce)(&BridgeEvent::UsingCloud {
                model: self.model(),
            });
        }
        self.cloud.transcribe(samples)
    }

    fn transcribe_timed(
        &self,
        samples: &[f32],
    ) -> Result<Vec<super::TimedSegment>, TranscribeError> {
        match self.local() {
            Some(local) => local.transcribe_timed(samples),
            None => self.cloud.transcribe_timed(samples),
        }
    }

    fn prepare(&self) {
        match self.local() {
            Some(local) => local.prepare(),
            None => self.cloud.prepare(),
        }
    }

    fn set_vocabulary(&self, terms: &[String]) {
        *self.vocabulary.lock().unwrap_or_else(|p| p.into_inner()) = terms.to_vec();
        if let Some(local) = self
            .local
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            local.set_vocabulary(terms);
        }
    }

    fn as_streaming(&self) -> Option<&dyn StreamingTranscriber> {
        None
    }

    fn last_detected_language(&self) -> Option<String> {
        self.local
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .and_then(|l| l.last_detected_language())
    }

    fn runtime_metadata(&self) -> RuntimeMetadata {
        self.local
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|l| l.runtime_metadata())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::VoxtypeCloudConfig;

    struct Fixed(&'static str);
    impl Transcriber for Fixed {
        fn transcribe(&self, _: &[f32]) -> Result<String, TranscribeError> {
            Ok(self.0.to_string())
        }
    }

    struct Harness {
        bridge: BridgeTranscriber,
        ready: Arc<AtomicBool>,
        fail: Arc<AtomicBool>,
        events: Arc<Mutex<Vec<BridgeEvent>>>,
    }

    fn harness() -> Harness {
        let ready = Arc::new(AtomicBool::new(false));
        let fail = Arc::new(AtomicBool::new(false));
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut config = Config::default();
        config.set_model_for(TranscriptionEngine::Gguf, "parakeet-tdt-0.6b-v3-q8_0.gguf");
        let (r, f, e) = (ready.clone(), fail.clone(), events.clone());
        let bridge = BridgeTranscriber::new(
            config,
            Box::new(Fixed("cloud text")),
            Box::new(move |_| r.load(Ordering::SeqCst)),
            Box::new(move |_| {
                if f.load(Ordering::SeqCst) {
                    Err(TranscribeError::InitFailed("bad weights".into()))
                } else {
                    Ok(Box::new(Fixed("local text")))
                }
            }),
            Box::new(move |event| e.lock().unwrap().push(event.clone())),
        );
        Harness {
            bridge,
            ready,
            fail,
            events,
        }
    }

    #[test]
    fn uses_the_cloud_until_the_model_lands_then_switches_visibly() {
        let h = harness();
        h.bridge.prepare();
        assert_eq!(h.bridge.transcribe(&[0.0]).unwrap(), "cloud text");
        assert_eq!(h.bridge.transcribe(&[0.0]).unwrap(), "cloud text");
        h.ready.store(true, Ordering::SeqCst);
        h.bridge.prepare();
        assert!(h.bridge.is_local());
        assert_eq!(h.bridge.transcribe(&[0.0]).unwrap(), "local text");
        // Staying local even if the readiness test flips back.
        h.ready.store(false, Ordering::SeqCst);
        assert_eq!(h.bridge.transcribe(&[0.0]).unwrap(), "local text");
        let model = "parakeet-tdt-0.6b-v3-q8_0.gguf".to_string();
        assert_eq!(
            *h.events.lock().unwrap(),
            vec![
                BridgeEvent::UsingCloud {
                    model: model.clone()
                },
                BridgeEvent::SwitchedToLocal { model },
            ],
            "announced once each, never silent"
        );
    }

    #[test]
    fn a_model_that_will_not_load_keeps_the_cloud_and_says_so_once() {
        let h = harness();
        h.ready.store(true, Ordering::SeqCst);
        h.fail.store(true, Ordering::SeqCst);
        assert_eq!(h.bridge.transcribe(&[0.0]).unwrap(), "cloud text");
        assert_eq!(h.bridge.transcribe(&[0.0]).unwrap(), "cloud text");
        let failures = h
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(e, BridgeEvent::LocalFailed { .. }))
            .count();
        assert_eq!(failures, 1);
        h.fail.store(false, Ordering::SeqCst);
        assert_eq!(
            h.bridge.transcribe(&[0.0]).unwrap(),
            "local text",
            "recovers on the next check"
        );
    }

    #[test]
    fn the_bridge_is_opt_in_and_only_for_a_missing_local_model() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.set_model_for(
            TranscriptionEngine::Whisper,
            &dir.path().join("ggml-x.bin").display().to_string(),
        );
        assert!(!local_model_ready_in(&config, dir.path()));
        assert!(!should_bridge(&config), "no [voxtype-cloud] table: never");
        config.voxtype_cloud = Some(VoxtypeCloudConfig::default());
        assert!(!should_bridge(&config), "bridge defaults off");
        config.voxtype_cloud.as_mut().unwrap().bridge = true;
        assert!(should_bridge(&config));
        std::fs::write(dir.path().join("ggml-x.bin"), b"x").unwrap();
        assert!(!should_bridge(&config), "the model is there");

        let mut cloud_engine = config.clone();
        cloud_engine.engine = TranscriptionEngine::VoxtypeCloud;
        assert!(
            !should_bridge(&cloud_engine),
            "a cloud engine has no local model to wait for"
        );
        let mut remote = config.clone();
        std::fs::remove_file(dir.path().join("ggml-x.bin")).unwrap();
        remote.whisper.mode = Some(WhisperMode::Remote);
        assert!(
            !should_bridge(&remote),
            "remote Whisper has no local model either"
        );
    }

    #[test]
    fn only_the_plain_local_setup_engine_is_bridged() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("downloading.bin").display().to_string();
        let mut config: Config = toml::from_str(&format!(
            "engine = \"whisper\"\n[whisper]\nmodel = \"{missing}\"\n\
             [voxtype-cloud]\nbridge = true\n\
             [profiles.other]\nengine = \"parakeet\"\nmodel = \"/nonexistent/parakeet-model\"\n"
        ))
        .unwrap();
        config.resolve_dictation();
        assert!(should_bridge(&config), "the plain local setup's own engine");

        // A profile naming another engine reports its missing model instead.
        let profile = config.for_profile("other").unwrap().unwrap();
        assert_eq!(profile.engine, TranscriptionEngine::Parakeet);
        assert!(!should_bridge(&profile));

        // So does a --model override that switches engine.
        let mut override_config = config.clone();
        override_config.set_model_for(TranscriptionEngine::Gguf, "/nonexistent/model.gguf");
        assert!(!should_bridge(&override_config));
    }

    #[test]
    fn catalog_models_are_ready_only_when_complete() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.set_model_for(TranscriptionEngine::Whisper, "base.en");
        assert!(!local_model_ready_in(&config, dir.path()));
        // A partial download: right name, no ggml header.
        std::fs::write(dir.path().join("ggml-base.en.bin"), b"partial").unwrap();
        assert!(!local_model_ready_in(&config, dir.path()));
    }

    #[test]
    fn every_event_says_where_audio_goes() {
        for event in [
            BridgeEvent::UsingCloud { model: "m".into() },
            BridgeEvent::SwitchedToLocal { model: "m".into() },
            BridgeEvent::LocalFailed {
                model: "m".into(),
                error: "e".into(),
            },
        ] {
            let (title, body) = event.title_and_body();
            assert!(title.starts_with("Voxtype:"));
            assert!(
                body.contains("Voxtype Cloud") || body.contains("stays on this computer"),
                "{body}"
            );
        }
    }
}
