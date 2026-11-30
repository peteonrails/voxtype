//! `engine = "voxtype-cloud"`: hosted batch transcription.
//!
//! The finished recording is uploaded in one request when recording stops.
//! Credentials, token renewal and encoding live in [`crate::cloud`]; this is
//! the [`Transcriber`] face of it.

use super::Transcriber;
use crate::cloud::{CloudError, Session};
use crate::config::VoxtypeCloudConfig;
use crate::error::TranscribeError;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub struct VoxtypeCloudTranscriber {
    session: Arc<Session>,
    renewing: Arc<AtomicBool>,
}

impl VoxtypeCloudTranscriber {
    /// Checks the endpoint and the device ID. A missing license key is not
    /// an error yet: the trial can be started while the daemon runs, and the
    /// first recording reports it if it is still missing.
    pub fn new(config: &VoxtypeCloudConfig) -> Result<Self, TranscribeError> {
        let session = Session::new(config).map_err(to_transcribe_error)?;
        if !crate::cloud::client::is_official_endpoint(session.endpoint()) {
            tracing::warn!(
                "Voxtype Cloud endpoint is {}, not {}: that server receives your license key \
                 ([voxtype-cloud] allow_custom_endpoint is on)",
                session.endpoint(),
                crate::config::VOXTYPE_CLOUD_DEFAULT_ENDPOINT
            );
        }
        match session.license() {
            Ok(key) => tracing::info!(
                "Configured Voxtype Cloud: endpoint={}, model={}, key from {}",
                session.endpoint(),
                config.model,
                key.source
            ),
            Err(e) => tracing::warn!("Voxtype Cloud: {e}"),
        }
        Ok(Self::from_session(session))
    }

    pub(crate) fn from_session(session: Session) -> Self {
        Self {
            session: Arc::new(session),
            renewing: Arc::new(AtomicBool::new(false)),
        }
    }
}

/// How a cloud failure reads to the daemon: configuration and credential
/// problems are configuration errors, unreachable is a network error, and
/// everything the service said is a remote error.
pub(crate) fn to_transcribe_error(error: CloudError) -> TranscribeError {
    match error {
        CloudError::Config(_)
        | CloudError::DeviceId(_)
        | CloudError::NoLicense
        | CloudError::Key(_)
        | CloudError::Store { .. } => TranscribeError::ConfigError(error.to_string()),
        CloudError::Network { .. } => TranscribeError::NetworkError(error.to_string()),
        _ => TranscribeError::RemoteError(error.to_string()),
    }
}

impl Transcriber for VoxtypeCloudTranscriber {
    fn transcribe(&self, samples: &[f32]) -> Result<String, TranscribeError> {
        if samples.is_empty() {
            return Ok(String::new());
        }
        let started = std::time::Instant::now();
        let text = self
            .session
            .transcribe(samples)
            .map_err(to_transcribe_error)?;
        super::log_transcription("Voxtype Cloud transcription", started, &text);
        Ok(text)
    }

    /// Meetings count against the monthly allowance by the audio uploaded,
    /// so they send only the speech.
    fn send_speech_only(&self) -> bool {
        true
    }

    /// Recording started: renew a lapsing token now, so the exchange is
    /// hidden behind the user speaking rather than added after.
    fn prepare(&self) {
        if self.renewing.swap(true, Ordering::AcqRel) {
            return;
        }
        let session = self.session.clone();
        let renewing = self.renewing.clone();
        std::thread::spawn(move || {
            if let Err(e) = session.token(false) {
                tracing::debug!("Voxtype Cloud token not renewed ahead of time: {e}");
            }
            renewing.store(false, Ordering::Release);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloud::mock::MockCloud;

    /// Meetings send the cloud only their speech, in one request a chunk.
    #[test]
    fn meetings_send_the_cloud_only_speech() {
        let dir = tempfile::tempdir().unwrap();
        let config = VoxtypeCloudConfig {
            endpoint: Some("http://127.0.0.1:9".into()),
            allow_custom_endpoint: true,
            ..Default::default()
        };
        let session =
            Session::with(&config, "c".repeat(64), dir.path().join("token.json"), None).unwrap();
        let cloud = VoxtypeCloudTranscriber::from_session(session);
        assert!(cloud.send_speech_only());
        assert!(!cloud.short_clips_are_cheap(), "one request per chunk");
    }

    #[test]
    fn transcribes_through_the_session_and_maps_errors() {
        let cloud = MockCloud::start();
        let dir = tempfile::tempdir().unwrap();
        let config = VoxtypeCloudConfig {
            endpoint: Some(cloud.endpoint.clone()),
            allow_custom_endpoint: true,
            license_key_file: Some(dir.path().join("key").display().to_string()),
            upload_format: crate::config::CloudUploadFormat::Wav,
            ..Default::default()
        };
        let device = "b".repeat(64);
        let session =
            || Session::with(&config, device.clone(), dir.path().join("token.json"), None).unwrap();

        let transcriber = VoxtypeCloudTranscriber::from_session(session());
        let err = transcriber.transcribe(&[0.1; 1600]).unwrap_err();
        assert!(
            matches!(err, TranscribeError::ConfigError(ref m) if m.contains("voxtype cloud trial")),
            "{err}"
        );
        assert_eq!(
            transcriber.transcribe(&[]).unwrap(),
            "",
            "silence is not uploaded"
        );

        crate::cloud::client::CloudClient::new(&cloud.endpoint, std::time::Duration::from_secs(5))
            .unwrap()
            .register_trial(&device)
            .map(|grant| {
                crate::cloud::store::write_private(
                    &dir.path().join("key"),
                    grant.license_key.as_bytes(),
                )
            })
            .unwrap()
            .unwrap();
        let transcriber = VoxtypeCloudTranscriber::from_session(session());
        transcriber.prepare();
        assert_eq!(
            transcriber.transcribe(&[0.1; 1600]).unwrap(),
            "hello from the cloud"
        );

        cloud.state().busy = true;
        assert!(matches!(
            transcriber.transcribe(&[0.1; 1600]),
            Err(TranscribeError::RemoteError(_))
        ));
    }
}
