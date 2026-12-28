//! Opt-in fallback from the remote backend to local Whisper (#843).
//!
//! With `[whisper] remote_fallback = true`, a recording whose remote request
//! cannot reach a working server is transcribed locally with `[whisper]
//! model` instead of being lost. The local model is loaded on the first
//! fallback, not at startup, so a remote setup that never fails never pays
//! for it in memory.
//!
//! What counts as unreachable is decided by [`RemoteTranscriber`]: transport
//! failures (DNS, connection refused, TLS, timeouts), 5xx answers, and 408
//! and 429. Other 4xx answers (a bad key, a wrong model or path) are
//! configuration errors: falling back on them would hide the mistake behind
//! working dictation, so they stay errors.
//!
//! The user is told once per outage: the first fallback posts a desktop
//! notification, later ones only log, and the next successful remote request
//! ends the outage so a later one is announced again.

use super::remote::{RemoteFailure, RemoteTranscriber};
use super::{RuntimeMetadata, StreamingTranscriber, TimedSegment, Transcriber};
use crate::config::{Config, InferenceConfig, WhisperConfig, WhisperMode};
use crate::error::TranscribeError;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Builds the local transcriber on first use.
type LocalFactory =
    Box<dyn Fn() -> Result<Box<dyn Transcriber>, TranscribeError> + Send + Sync + 'static>;

/// Tells the user, once per outage, that the local model was used.
type Notify = Arc<dyn Fn(&str, &str) + Send + Sync + 'static>;

/// Local Whisper from the remote `config`, loaded with `inference`.
fn local_whisper_factory(
    config: &WhisperConfig,
    config_path: Option<std::path::PathBuf>,
    inference: Option<&InferenceConfig>,
) -> LocalFactory {
    let mut local_config = config.clone();
    local_config.mode = Some(WhisperMode::Local);
    local_config.backend = None;
    let inference = inference.cloned();
    Box::new(move || {
        super::create_transcriber_with_inference(
            &local_config,
            config_path.clone(),
            inference.as_ref(),
        )
    })
}

pub struct RemoteFallbackTranscriber {
    remote: RemoteTranscriber,
    make_local: LocalFactory,
    local: Mutex<Option<Arc<dyn Transcriber>>>,
    /// The latest vocabulary, replayed onto the local transcriber when it is
    /// created after the vocabulary was set.
    vocabulary: Mutex<Vec<String>>,
    /// Set from the first fallback until a remote request succeeds again.
    in_outage: AtomicBool,
    /// Whether the most recent transcription ran on the local fallback.
    last_used_local: AtomicBool,
    notify: Notify,
    local_model: String,
    fallback_on_empty: bool,
}

impl RemoteFallbackTranscriber {
    /// Remote transcription with local Whisper (`config.model`) as the
    /// fallback, announced with a desktop notification. `inference` is the
    /// `[inference]` section the local model loads with.
    pub fn new(
        config: &WhisperConfig,
        config_path: Option<std::path::PathBuf>,
        inference: Option<&InferenceConfig>,
    ) -> Result<Self, TranscribeError> {
        let notify: Notify = Arc::new(crate::notification::send_sync);
        Self::with_parts(
            RemoteTranscriber::new(config)?,
            config.model.clone(),
            local_whisper_factory(config, config_path, inference),
            notify,
            false,
        )
    }

    /// Remote Whisper transcription falling back to any configured local
    /// engine (such as Parakeet or local Whisper) from `local_config`.
    pub fn with_local_config(
        whisper: &WhisperConfig,
        local_config: Config,
        fallback_on_empty: bool,
    ) -> Result<Self, TranscribeError> {
        let label = format!(
            "{} ({})",
            local_config.engine.name(),
            local_config.model_name()
        );
        let notify: Notify = Arc::new(crate::notification::send_sync);
        Self::with_parts(
            RemoteTranscriber::new(whisper)?,
            label,
            Box::new(move || super::create_engine_transcriber(&local_config)),
            notify,
            fallback_on_empty,
        )
    }

    fn with_parts(
        remote: RemoteTranscriber,
        local_model: String,
        make_local: LocalFactory,
        notify: Notify,
        fallback_on_empty: bool,
    ) -> Result<Self, TranscribeError> {
        tracing::info!(
            "Remote fallback enabled: local model '{}' is used when the remote server is unreachable",
            local_model
        );
        Ok(Self {
            remote,
            make_local,
            local: Mutex::new(None),
            vocabulary: Mutex::new(Vec::new()),
            in_outage: AtomicBool::new(false),
            last_used_local: AtomicBool::new(false),
            notify,
            local_model,
            fallback_on_empty,
        })
    }

    /// The local transcriber, created on first use.
    fn local(&self) -> Result<Arc<dyn Transcriber>, TranscribeError> {
        let mut slot = self
            .local
            .lock()
            .map_err(|_| TranscribeError::InitFailed("fallback lock poisoned".into()))?;
        if let Some(local) = slot.as_ref() {
            return Ok(local.clone());
        }
        tracing::info!(
            "Loading local model '{}' for remote fallback",
            self.local_model
        );
        let local: Arc<dyn Transcriber> = Arc::from((self.make_local)()?);
        if let Ok(terms) = self.vocabulary.lock() {
            if !terms.is_empty() {
                local.set_vocabulary(&terms);
            }
        }
        *slot = Some(local.clone());
        Ok(local)
    }

    /// A remote request succeeded: end any outage.
    fn reached(&self) {
        if self.in_outage.swap(false, Ordering::SeqCst) {
            tracing::info!("Remote transcription server reachable again");
        }
    }

    /// The remote server could not be reached: log, announce the outage
    /// once, and run `local` on the local transcriber.
    fn fall_back<T>(
        &self,
        failure: TranscribeError,
        local: impl FnOnce(&dyn Transcriber) -> Result<T, TranscribeError>,
    ) -> Result<T, TranscribeError> {
        tracing::warn!(
            "Remote transcription unreachable ({}); using local model '{}'",
            failure,
            self.local_model
        );
        let transcriber = match self.local() {
            Ok(t) => t,
            Err(e) => {
                tracing::error!("Remote fallback could not load the local model: {}", e);
                // The remote failure is what the user needs to fix first.
                return Err(failure);
            }
        };
        let result = local(transcriber.as_ref())?;
        if !self.in_outage.swap(true, Ordering::SeqCst) {
            (self.notify)(
                "Voxtype: remote transcription unreachable",
                &format!(
                    "Used the local model ({}) instead. Voxtype keeps trying the \
                     remote server first and tells you again if a later outage starts.",
                    self.local_model
                ),
            );
        }
        Ok(result)
    }
}

impl Transcriber for RemoteFallbackTranscriber {
    fn transcribe(&self, samples: &[f32]) -> Result<String, TranscribeError> {
        match self.remote.transcribe_reporting(samples) {
            Ok(text) if self.fallback_on_empty && text.trim().is_empty() && !samples.is_empty() => {
                let reason = TranscribeError::RemoteError(
                    "Remote server returned an empty transcript".into(),
                );
                match self.fall_back(reason, |t| t.transcribe(samples)) {
                    Ok(local_text) => {
                        self.last_used_local.store(true, Ordering::Release);
                        Ok(local_text)
                    }
                    Err(_) => {
                        self.last_used_local.store(false, Ordering::Release);
                        Ok(text)
                    }
                }
            }
            Ok(text) => {
                self.last_used_local.store(false, Ordering::Release);
                self.reached();
                Ok(text)
            }
            Err(RemoteFailure::Unreachable(e)) => {
                let text = self.fall_back(e, |t| t.transcribe(samples))?;
                self.last_used_local.store(true, Ordering::Release);
                Ok(text)
            }
            Err(RemoteFailure::Refused(e)) => Err(e),
        }
    }

    fn transcribe_timed(&self, samples: &[f32]) -> Result<Vec<TimedSegment>, TranscribeError> {
        match self.remote.transcribe_timed_reporting(samples) {
            Ok(segments) => {
                self.last_used_local.store(false, Ordering::Release);
                self.reached();
                Ok(segments)
            }
            Err(RemoteFailure::Unreachable(e)) => {
                let segments = self.fall_back(e, |t| t.transcribe_timed(samples))?;
                self.last_used_local.store(true, Ordering::Release);
                Ok(segments)
            }
            Err(RemoteFailure::Refused(e)) => Err(e),
        }
    }

    fn last_detected_language(&self) -> Option<String> {
        if self.last_used_local.load(Ordering::Acquire) {
            self.local
                .lock()
                .ok()
                .and_then(|slot| slot.as_ref().and_then(|t| t.last_detected_language()))
        } else {
            self.remote.last_detected_language()
        }
    }

    fn prepare(&self) {
        self.remote.prepare();
    }

    fn set_vocabulary(&self, terms: &[String]) {
        self.remote.set_vocabulary(terms);
        if let Ok(mut vocabulary) = self.vocabulary.lock() {
            vocabulary.clear();
            vocabulary.extend_from_slice(terms);
        }
        if let Ok(slot) = self.local.try_lock() {
            if let Some(local) = slot.as_ref() {
                local.set_vocabulary(terms);
            }
        }
    }

    fn runtime_metadata(&self) -> RuntimeMetadata {
        if self.last_used_local.load(Ordering::Acquire) {
            self.local
                .lock()
                .ok()
                .and_then(|slot| slot.as_ref().map(|t| t.runtime_metadata()))
                .unwrap_or_default()
        } else {
            self.remote.runtime_metadata()
        }
    }
}

/// Whether a cloud engine error is transient / connectivity-related and
/// eligible for local fallback. Configuration and authentication errors
/// (`ConfigError`) and invalid audio (`AudioFormat`) are never swallowed.
pub fn is_transient_cloud_error(err: &TranscribeError) -> bool {
    matches!(
        err,
        TranscribeError::NetworkError(_) | TranscribeError::RemoteError(_)
    )
}

/// Generalized cloud-to-local fallback wrapper for any cloud engine
/// (ElevenLabs, Deepgram, xAI, AssemblyAI, Soniox, Voxtype Cloud) falling
/// back lazily to any configured local engine (`[dictation] local_engine`,
/// such as Parakeet or local Whisper).
pub struct CloudFallbackTranscriber {
    cloud: Box<dyn Transcriber>,
    make_local: LocalFactory,
    local: Mutex<Option<Arc<dyn Transcriber>>>,
    vocabulary: Mutex<Vec<String>>,
    in_outage: AtomicBool,
    last_used_local: AtomicBool,
    notify: Notify,
    local_label: String,
    fallback_on_empty: bool,
}

impl CloudFallbackTranscriber {
    /// Wrap `cloud` so transient errors (and optionally empty transcripts)
    /// lazily load and run `local_config`.
    pub fn new(cloud: Box<dyn Transcriber>, local_config: Config, fallback_on_empty: bool) -> Self {
        let label = format!(
            "{} ({})",
            local_config.engine.name(),
            local_config.model_name()
        );
        let notify: Notify = Arc::new(crate::notification::send_sync);
        Self::with_parts(
            cloud,
            label,
            Box::new(move || super::create_engine_transcriber(&local_config)),
            notify,
            fallback_on_empty,
        )
    }

    fn with_parts(
        cloud: Box<dyn Transcriber>,
        local_label: String,
        make_local: LocalFactory,
        notify: Notify,
        fallback_on_empty: bool,
    ) -> Self {
        tracing::info!(
            "Cloud local fallback enabled: '{}' is used when the cloud provider fails transiently{}",
            local_label,
            if fallback_on_empty {
                " or returns empty"
            } else {
                ""
            }
        );
        Self {
            cloud,
            make_local,
            local: Mutex::new(None),
            vocabulary: Mutex::new(Vec::new()),
            in_outage: AtomicBool::new(false),
            last_used_local: AtomicBool::new(false),
            notify,
            local_label,
            fallback_on_empty,
        }
    }

    fn local(&self) -> Result<Arc<dyn Transcriber>, TranscribeError> {
        let mut slot = self
            .local
            .lock()
            .map_err(|_| TranscribeError::InitFailed("fallback lock poisoned".into()))?;
        if let Some(local) = slot.as_ref() {
            return Ok(local.clone());
        }
        tracing::info!(
            "Loading local fallback '{}' after cloud failure",
            self.local_label
        );
        let local: Arc<dyn Transcriber> = Arc::from((self.make_local)()?);
        if let Ok(terms) = self.vocabulary.lock() {
            if !terms.is_empty() {
                local.set_vocabulary(&terms);
            }
        }
        *slot = Some(local.clone());
        Ok(local)
    }

    fn reached(&self) {
        if self.in_outage.swap(false, Ordering::SeqCst) {
            tracing::info!("Cloud transcription provider reachable again");
        }
    }

    fn fall_back<T>(
        &self,
        failure: TranscribeError,
        local: impl FnOnce(&dyn Transcriber) -> Result<T, TranscribeError>,
    ) -> Result<T, TranscribeError> {
        tracing::warn!(
            "Cloud transcription failed ({}); falling back to local '{}'",
            failure,
            self.local_label
        );
        let transcriber = match self.local() {
            Ok(t) => t,
            Err(e) => {
                tracing::error!(
                    "Cloud fallback could not load local engine '{}': {}",
                    self.local_label,
                    e
                );
                return Err(failure);
            }
        };
        let result = local(transcriber.as_ref())?;
        if !self.in_outage.swap(true, Ordering::SeqCst) {
            (self.notify)(
                "Voxtype: cloud transcription unavailable",
                &format!(
                    "Used local {} instead. Voxtype keeps trying the cloud \
                     provider first and tells you again if a later outage starts.",
                    self.local_label
                ),
            );
        }
        Ok(result)
    }
}

impl Transcriber for CloudFallbackTranscriber {
    fn transcribe(&self, samples: &[f32]) -> Result<String, TranscribeError> {
        match self.cloud.transcribe(samples) {
            Ok(text) if self.fallback_on_empty && text.trim().is_empty() && !samples.is_empty() => {
                let reason = TranscribeError::RemoteError(
                    "Cloud provider returned an empty transcript".into(),
                );
                match self.fall_back(reason, |t| t.transcribe(samples)) {
                    Ok(local_text) => {
                        self.last_used_local.store(true, Ordering::Release);
                        Ok(local_text)
                    }
                    Err(_) => {
                        self.last_used_local.store(false, Ordering::Release);
                        Ok(text)
                    }
                }
            }
            Ok(text) => {
                self.last_used_local.store(false, Ordering::Release);
                self.reached();
                Ok(text)
            }
            Err(e) if is_transient_cloud_error(&e) => {
                let text = self.fall_back(e, |t| t.transcribe(samples))?;
                self.last_used_local.store(true, Ordering::Release);
                Ok(text)
            }
            Err(e) => Err(e),
        }
    }

    fn transcribe_timed(&self, samples: &[f32]) -> Result<Vec<TimedSegment>, TranscribeError> {
        match self.cloud.transcribe_timed(samples) {
            Ok(segments) => {
                self.last_used_local.store(false, Ordering::Release);
                self.reached();
                Ok(segments)
            }
            Err(e) if is_transient_cloud_error(&e) => {
                let segments = self.fall_back(e, |t| t.transcribe_timed(samples))?;
                self.last_used_local.store(true, Ordering::Release);
                Ok(segments)
            }
            Err(e) => Err(e),
        }
    }

    fn send_speech_only(&self) -> bool {
        self.cloud.send_speech_only()
    }

    fn as_streaming(&self) -> Option<&dyn StreamingTranscriber> {
        self.cloud.as_streaming()
    }

    fn last_detected_language(&self) -> Option<String> {
        if self.last_used_local.load(Ordering::Acquire) {
            self.local
                .lock()
                .ok()
                .and_then(|slot| slot.as_ref().and_then(|t| t.last_detected_language()))
        } else {
            self.cloud.last_detected_language()
        }
    }

    fn prepare(&self) {
        self.cloud.prepare();
    }

    fn set_vocabulary(&self, terms: &[String]) {
        self.cloud.set_vocabulary(terms);
        if let Ok(mut vocabulary) = self.vocabulary.lock() {
            vocabulary.clear();
            vocabulary.extend_from_slice(terms);
        }
        if let Ok(slot) = self.local.try_lock() {
            if let Some(local) = slot.as_ref() {
                local.set_vocabulary(terms);
            }
        }
    }

    fn runtime_metadata(&self) -> RuntimeMetadata {
        if self.last_used_local.load(Ordering::Acquire) {
            self.local
                .lock()
                .ok()
                .and_then(|slot| slot.as_ref().map(|t| t.runtime_metadata()))
                .unwrap_or_default()
        } else {
            self.cloud.runtime_metadata()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;

    const TIMEOUT: Duration = Duration::from_secs(60);

    /// Answer one request per entry of `replies` on a loopback port, in
    /// order. Nothing here reaches a real provider.
    fn serve(replies: Vec<(&'static str, &'static str)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for (status, body) in replies {
                let Ok((stream, _)) = listener.accept() else {
                    return;
                };
                let _ = stream.set_read_timeout(Some(TIMEOUT));
                let mut reader = BufReader::new(stream);
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    if line == "\r\n" {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':') {
                        if name.eq_ignore_ascii_case("content-length") {
                            length = value.trim().parse().unwrap_or(0);
                        }
                    }
                }
                let mut sink = vec![0; length];
                let _ = reader.read_exact(&mut sink);
                let mut stream = reader.into_inner();
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        format!("http://{address}")
    }

    /// An endpoint where nothing listens.
    fn closed_port() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        format!("http://{address}")
    }

    struct FakeLocal {
        vocabulary: Arc<Mutex<Vec<String>>>,
    }

    impl Transcriber for FakeLocal {
        fn transcribe(&self, _samples: &[f32]) -> Result<String, TranscribeError> {
            Ok("local text".to_string())
        }
        fn set_vocabulary(&self, terms: &[String]) {
            *self.vocabulary.lock().unwrap() = terms.to_vec();
        }
    }

    struct Harness {
        fallback: RemoteFallbackTranscriber,
        loads: Arc<AtomicUsize>,
        notices: Arc<AtomicUsize>,
        vocabulary: Arc<Mutex<Vec<String>>>,
    }

    fn harness(endpoint: String, local_loads: bool) -> Harness {
        let config = WhisperConfig {
            mode: Some(WhisperMode::Remote),
            remote_endpoint: Some(endpoint),
            remote_timeout_secs: Some(TIMEOUT.as_secs()),
            remote_fallback: true,
            ..Default::default()
        };
        let loads = Arc::new(AtomicUsize::new(0));
        let notices = Arc::new(AtomicUsize::new(0));
        let vocabulary = Arc::new(Mutex::new(Vec::new()));
        let (l, v) = (loads.clone(), vocabulary.clone());
        let make_local: LocalFactory = Box::new(move || {
            l.fetch_add(1, Ordering::SeqCst);
            if local_loads {
                Ok(Box::new(FakeLocal {
                    vocabulary: v.clone(),
                }) as Box<dyn Transcriber>)
            } else {
                Err(TranscribeError::ModelNotFound("base.en".into()))
            }
        });
        let n = notices.clone();
        let notify: Notify = Arc::new(move |_, _| {
            n.fetch_add(1, Ordering::SeqCst);
        });
        let fallback = RemoteFallbackTranscriber::with_parts(
            RemoteTranscriber::new(&config).unwrap(),
            "base.en".into(),
            make_local,
            notify,
            false,
        )
        .unwrap();
        Harness {
            fallback,
            loads,
            notices,
            vocabulary,
        }
    }

    const AUDIO: [f32; 160] = [0.0; 160];

    #[test]
    fn a_refused_connection_falls_back_and_notifies_once() {
        let h = harness(closed_port(), true);
        assert_eq!(h.fallback.transcribe(&AUDIO).unwrap(), "local text");
        assert_eq!(h.fallback.transcribe(&AUDIO).unwrap(), "local text");
        assert_eq!(h.notices.load(Ordering::SeqCst), 1);
        assert_eq!(h.loads.load(Ordering::SeqCst), 1, "local model loaded once");
    }

    #[test]
    fn server_errors_and_rate_limits_fall_back() {
        for status in [
            "500 Internal Server Error",
            "503 Service Unavailable",
            "429 Too Many Requests",
            "408 Request Timeout",
        ] {
            let h = harness(serve(vec![(status, r#"{"error":"x"}"#)]), true);
            assert_eq!(
                h.fallback.transcribe(&AUDIO).unwrap(),
                "local text",
                "{status}"
            );
        }
    }

    #[test]
    fn auth_and_request_errors_do_not_fall_back() {
        for status in [
            "401 Unauthorized",
            "403 Forbidden",
            "404 Not Found",
            "400 Bad Request",
        ] {
            let h = harness(serve(vec![(status, r#"{"error":"x"}"#)]), true);
            let err = h.fallback.transcribe(&AUDIO).unwrap_err();
            assert!(err.to_string().contains(&status[..3]), "{status}: {err}");
            assert_eq!(h.loads.load(Ordering::SeqCst), 0, "{status}");
            assert_eq!(h.notices.load(Ordering::SeqCst), 0, "{status}");
        }
    }

    #[test]
    fn a_reachable_server_ends_the_outage_so_the_next_one_is_announced() {
        let h = harness(
            serve(vec![
                ("503 Service Unavailable", "{}"),
                ("200 OK", r#"{"text":"remote text"}"#),
                ("503 Service Unavailable", "{}"),
            ]),
            true,
        );
        assert_eq!(h.fallback.transcribe(&AUDIO).unwrap(), "local text");
        assert_eq!(h.fallback.transcribe(&AUDIO).unwrap(), "remote text");
        assert_eq!(h.fallback.transcribe(&AUDIO).unwrap(), "local text");
        assert_eq!(h.notices.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn timed_transcription_falls_back_too() {
        let h = harness(closed_port(), true);
        let segments = h.fallback.transcribe_timed(&AUDIO).unwrap();
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].text, "local text");
    }

    #[test]
    fn vocabulary_set_before_the_first_fallback_reaches_the_local_model() {
        let h = harness(closed_port(), true);
        h.fallback.set_vocabulary(&["Voxtype".into()]);
        h.fallback.transcribe(&AUDIO).unwrap();
        assert_eq!(*h.vocabulary.lock().unwrap(), vec!["Voxtype".to_string()]);
    }

    #[test]
    fn a_local_model_that_cannot_load_reports_the_remote_failure() {
        let h = harness(closed_port(), false);
        let err = h.fallback.transcribe(&AUDIO).unwrap_err();
        assert!(matches!(err, TranscribeError::NetworkError(_)), "{err}");
        assert_eq!(h.notices.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn the_factory_only_wraps_when_asked() {
        let mut config = WhisperConfig {
            mode: Some(WhisperMode::Remote),
            remote_endpoint: Some("http://localhost:9".into()),
            ..Default::default()
        };
        assert!(!config.remote_fallback, "off by default");
        assert!(super::super::create_transcriber_with_config_path(&config, None).is_ok());
        config.remote_fallback = true;
        assert!(super::super::create_transcriber_with_config_path(&config, None).is_ok());
    }

    /// #1297: the local fallback model loads with `[inference]`. The native
    /// engine reads the device before it opens the model, and says so when
    /// it does not have that device, so no model file is needed.
    #[test]
    fn the_local_fallback_loads_with_the_inference_section() {
        use crate::test_support::{own_process, LogCapture};
        if !own_process(
            "transcribe::remote_fallback::tests::the_local_fallback_loads_with_the_inference_section",
            |child| {
                child
                    .env("VOXTYPE_RUNTIME", "native")
                    .env_remove("VOXTYPE_VULKAN_DEVICE");
            },
        ) {
            return;
        }
        let config = WhisperConfig {
            mode: Some(WhisperMode::Remote),
            remote_endpoint: Some("http://localhost:9".into()),
            model: "/nonexistent/ggml-none.bin".into(),
            gpu_wait_secs: 0,
            ..Default::default()
        };
        let inference = InferenceConfig {
            device: Some("warp".into()),
            ..Default::default()
        };
        let capture = LogCapture::at(tracing::Level::WARN);
        let make_local = local_whisper_factory(&config, None, Some(&inference));
        assert!(make_local().is_err(), "no such model");
        let logged = capture.text();
        assert!(
            logged.contains("[inference] device = \"warp\" is not a device"),
            "{logged}"
        );
    }

    struct FakeCloud {
        replies: Mutex<Vec<Result<String, TranscribeError>>>,
        vocabulary: Arc<Mutex<Vec<String>>>,
    }

    impl Transcriber for FakeCloud {
        fn transcribe(&self, _samples: &[f32]) -> Result<String, TranscribeError> {
            self.replies.lock().unwrap().remove(0)
        }
        fn set_vocabulary(&self, terms: &[String]) {
            *self.vocabulary.lock().unwrap() = terms.to_vec();
        }
    }

    struct CloudHarness {
        wrapper: CloudFallbackTranscriber,
        loads: Arc<AtomicUsize>,
        notices: Arc<AtomicUsize>,
        vocab: Arc<Mutex<Vec<String>>>,
    }

    fn cloud_harness(
        replies: Vec<Result<String, TranscribeError>>,
        fallback_on_empty: bool,
    ) -> CloudHarness {
        let loads = Arc::new(AtomicUsize::new(0));
        let notices = Arc::new(AtomicUsize::new(0));
        let local_vocab = Arc::new(Mutex::new(Vec::new()));
        let cloud_vocab = Arc::new(Mutex::new(Vec::new()));
        let (l, v) = (loads.clone(), local_vocab.clone());
        let make_local: LocalFactory = Box::new(move || {
            l.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(FakeLocal {
                vocabulary: v.clone(),
            }) as Box<dyn Transcriber>)
        });
        let n = notices.clone();
        let notify: Notify = Arc::new(move |_, _| {
            n.fetch_add(1, Ordering::SeqCst);
        });
        let cloud = Box::new(FakeCloud {
            replies: Mutex::new(replies),
            vocabulary: cloud_vocab,
        });
        let wrapper = CloudFallbackTranscriber::with_parts(
            cloud,
            "parakeet (parakeet-tdt)".into(),
            make_local,
            notify,
            fallback_on_empty,
        );
        CloudHarness {
            wrapper,
            loads,
            notices,
            vocab: local_vocab,
        }
    }

    #[test]
    fn cloud_fallback_handles_transient_errors_and_recovers() {
        let h = cloud_harness(
            vec![
                Err(TranscribeError::NetworkError("dns failed".into())),
                Err(TranscribeError::RemoteError("HTTP 503".into())),
                Ok("cloud ok".into()),
                Err(TranscribeError::RemoteError("HTTP 429".into())),
            ],
            false,
        );
        h.wrapper.set_vocabulary(&["Voxtype".into()]);
        assert_eq!(h.wrapper.transcribe(&AUDIO).unwrap(), "local text");
        assert_eq!(h.wrapper.transcribe(&AUDIO).unwrap(), "local text");
        assert_eq!(h.notices.load(Ordering::SeqCst), 1, "one notice per outage");
        assert_eq!(
            h.loads.load(Ordering::SeqCst),
            1,
            "local model loaded lazily once"
        );
        assert_eq!(*h.vocab.lock().unwrap(), vec!["Voxtype".to_string()]);

        assert_eq!(h.wrapper.transcribe(&AUDIO).unwrap(), "cloud ok");
        assert_eq!(h.wrapper.transcribe(&AUDIO).unwrap(), "local text");
        assert_eq!(
            h.notices.load(Ordering::SeqCst),
            2,
            "new outage notifies again"
        );
    }

    #[test]
    fn cloud_fallback_refuses_config_and_auth_errors() {
        let h = cloud_harness(
            vec![Err(TranscribeError::ConfigError("invalid API key".into()))],
            false,
        );
        let err = h.wrapper.transcribe(&AUDIO).unwrap_err();
        assert!(matches!(err, TranscribeError::ConfigError(_)), "{err}");
        assert_eq!(h.loads.load(Ordering::SeqCst), 0);
        assert_eq!(h.notices.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn cloud_fallback_on_empty_is_opt_in() {
        let off = cloud_harness(vec![Ok("   ".into())], false);
        assert_eq!(off.wrapper.transcribe(&AUDIO).unwrap(), "   ");
        assert_eq!(off.loads.load(Ordering::SeqCst), 0);

        let on = cloud_harness(vec![Ok("   ".into())], true);
        assert_eq!(on.wrapper.transcribe(&AUDIO).unwrap(), "local text");
        assert_eq!(on.loads.load(Ordering::SeqCst), 1);
        assert_eq!(on.notices.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn local_fallback_config_uses_configured_local_engine() {
        let mut cfg = Config {
            engine: crate::config::TranscriptionEngine::ElevenLabs,
            ..Config::default()
        };
        cfg.dictation.source = Some(crate::config::DictationSource::Cloud);
        cfg.dictation.cloud_engine = Some("elevenlabs".into());
        cfg.dictation.local_engine = Some("parakeet".into());
        cfg.dictation.local_fallback = true;
        cfg.dictation.fallback_on_empty = true;
        assert!(cfg.cloud_fallback_enabled());

        let local = cfg.local_fallback_config();
        assert_eq!(local.engine, crate::config::TranscriptionEngine::Parakeet);
        assert!(!local.dictation.local_fallback);
        assert!(!local.whisper.remote_fallback);
    }
}
