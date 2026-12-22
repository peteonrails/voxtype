//! The client against the local mock of the service. No real endpoint is
//! ever called.

use super::mock::MockCloud;
use super::*;
use std::os::unix::fs::PermissionsExt;

const DEVICE: &str = "a11ce0ffee5eed000123456789abcdef0123456789abcdef0123456789abcdef";

struct Fixture {
    cloud: MockCloud,
    dir: tempfile::TempDir,
    config: VoxtypeCloudConfig,
}

impl Fixture {
    fn new() -> Self {
        let cloud = MockCloud::start();
        let dir = tempfile::tempdir().unwrap();
        let config = VoxtypeCloudConfig {
            endpoint: Some(cloud.endpoint.clone()),
            allow_custom_endpoint: true,
            license_key_file: Some(dir.path().join("keys/voxtype-cloud").display().to_string()),
            upload_format: CloudUploadFormat::Wav,
            timeout_secs: Some(10),
            ..Default::default()
        };
        Self { cloud, dir, config }
    }

    fn key_path(&self) -> PathBuf {
        self.dir.path().join("keys/voxtype-cloud")
    }

    fn token_path(&self) -> PathBuf {
        self.dir.path().join("runtime").join(store::TOKEN_FILE)
    }

    fn session(&self) -> Session {
        Session::with(&self.config, DEVICE.into(), self.token_path(), None).unwrap()
    }

    fn trial(&self) -> Result<TrialStarted, CloudError> {
        self.session().start_trial(&self.key_path())
    }
}

fn speech() -> Vec<f32> {
    vec![0.1; 8_000]
}

#[test]
fn a_trial_starts_with_the_device_id_alone_and_dictation_follows() {
    let f = Fixture::new();
    let started = f.trial().unwrap();
    assert!(started.registered);
    assert_eq!(started.model, "whisper-large-v3-turbo");
    assert_eq!(started.monthly_audio_seconds, Some(9600.0));
    assert_eq!(started.device, &DEVICE[..8]);

    // Only the device id was sent: no challenge, no hostname, nothing else.
    let bodies = f.cloud.state().trial_bodies.clone();
    assert_eq!(bodies.len(), 1);
    let sent: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
    assert_eq!(sent, serde_json::json!({ "device_id": DEVICE }));

    // The key is private and where the resolver looks; the token is cached privately.
    let key = std::fs::read_to_string(f.key_path()).unwrap();
    let key = key.trim_end();
    assert!(key.starts_with("vxtrial1_"), "{key}");
    assert_eq!(key.len(), 85, "the service's trial key shape: {key}");
    assert_eq!(
        std::fs::metadata(f.key_path())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(f.token_path())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert!(
        !std::fs::read_to_string(f.token_path())
            .unwrap()
            .contains(key.trim()),
        "the key is not in the token cache"
    );

    // First dictation from a new session reuses the cached token: no exchange.
    let text = f.session().transcribe(&speech()).unwrap();
    assert_eq!(text, "hello from the cloud");
    let state = f.cloud.state();
    assert_eq!(state.count("POST /v1/auth/token"), 0);
    assert_eq!(
        state.uploads,
        vec![mock::Upload {
            kind: "wav",
            model: "whisper-large-v3-turbo".into(),
            language: None,
            response_format: "json".into(),
        }]
    );
}

#[test]
fn starting_again_with_a_working_key_does_not_register_again() {
    let f = Fixture::new();
    f.trial().unwrap();
    let again = f.trial().unwrap();
    assert!(!again.registered);
    assert_eq!(f.cloud.state().count("POST /v1/trial/devices"), 1);
}

#[test]
fn an_expiring_token_is_renewed_before_the_request() {
    let f = Fixture::new();
    // Tokens that are inside the renewal margin the moment they are issued.
    f.cloud.state().token_ttl = 30;
    f.trial().unwrap();
    let session = f.session();
    session.transcribe(&speech()).unwrap();
    session.transcribe(&speech()).unwrap();
    let state = f.cloud.state();
    assert_eq!(
        state.count("POST /v1/auth/token"),
        2,
        "each request renewed its lapsing token"
    );
    assert_eq!(state.uploads.len(), 2);
}

#[test]
fn a_401_renews_the_token_once_and_retries() {
    let f = Fixture::new();
    f.trial().unwrap();
    f.cloud.state().drop_tokens();
    let text = f.session().transcribe(&speech()).unwrap();
    assert_eq!(text, "hello from the cloud");
    let state = f.cloud.state();
    assert_eq!(state.count("POST /v1/audio/transcriptions"), 2);
    assert_eq!(state.count("POST /v1/auth/token"), 1);
}

#[test]
fn a_revoked_key_is_reported_and_a_new_trial_replaces_it() {
    let f = Fixture::new();
    f.trial().unwrap();
    f.cloud.state().revoke_everything();
    let err = f.session().transcribe(&speech()).unwrap_err();
    assert_eq!(err, CloudError::Unauthorized);
    assert!(err.to_string().contains("voxtype cloud trial"));
    assert_eq!(
        f.cloud.state().count("POST /v1/audio/transcriptions"),
        1,
        "no retry loop"
    );

    let started = f.trial().unwrap();
    assert!(
        started.registered,
        "a dead trial key in voxtype's own file is replaced"
    );
    assert_eq!(
        f.session().transcribe(&speech()).unwrap(),
        "hello from the cloud"
    );
}

#[test]
fn a_key_the_user_supplied_is_never_replaced() {
    let f = Fixture::new();
    f.trial().unwrap();
    f.cloud.state().revoke_everything();
    // The same key, but from a file voxtype did not write.
    let theirs = f.dir.path().join("my-key");
    std::fs::copy(f.key_path(), &theirs).unwrap();
    let session = Session::with(
        &VoxtypeCloudConfig {
            license_key_file: Some(theirs.display().to_string()),
            ..f.config.clone()
        },
        DEVICE.into(),
        f.token_path(),
        None,
    )
    .unwrap();
    assert_eq!(
        session.start_trial(&f.key_path()).unwrap_err(),
        CloudError::Unauthorized
    );
    assert_eq!(f.cloud.state().count("POST /v1/trial/devices"), 1);
}

#[test]
fn the_monthly_cap_and_a_busy_service_are_reported_plainly() {
    let f = Fixture::new();
    f.trial().unwrap();
    f.cloud.state().monthly_cap_reached = true;
    let err = f.session().transcribe(&speech()).unwrap_err();
    assert!(matches!(err, CloudError::MonthlyCapReached { .. }));
    // In local time, so the date depends on the time zone.
    assert!(err.to_string().contains("they reset "), "{err}");
    assert!(!err.to_string().contains("T00:00"), "{err}");
    f.cloud.state().monthly_cap_reached = false;
    f.cloud.state().busy = true;
    assert!(matches!(
        f.session().transcribe(&speech()).unwrap_err(),
        CloudError::Busy { .. }
    ));
}

#[test]
fn closed_trials_write_nothing() {
    let f = Fixture::new();
    f.cloud.state().trials_open = false;
    assert_eq!(f.trial().unwrap_err(), CloudError::TrialsClosed);
    assert!(!f.key_path().exists());
    f.cloud.state().trials_open = true;
    f.cloud.state().require_challenge = true;
    assert_eq!(
        f.trial().unwrap_err(),
        CloudError::TrialsClosed,
        "Turnstile required: stay local"
    );
    assert!(!f.key_path().exists());
}

#[test]
fn without_a_key_dictation_says_how_to_start_the_trial() {
    let f = Fixture::new();
    let err = f.session().transcribe(&speech()).unwrap_err();
    assert_eq!(err, CloudError::NoLicense);
    assert!(
        f.cloud.state().calls.is_empty(),
        "nothing is sent without a key"
    );
}

#[test]
fn a_key_file_others_can_read_is_refused() {
    let f = Fixture::new();
    f.trial().unwrap();
    std::fs::set_permissions(f.key_path(), std::fs::Permissions::from_mode(0o644)).unwrap();
    let err = f.session().transcribe(&speech()).unwrap_err();
    assert!(
        matches!(err, CloudError::Key(ref why) if why.contains("chmod 600")),
        "{err}"
    );
    assert_eq!(f.cloud.state().count("POST /v1/audio/transcriptions"), 0);
}

#[test]
fn language_is_sent_when_set() {
    let mut f = Fixture::new();
    f.config.language = Some("de".into());
    f.trial().unwrap();
    f.session().transcribe(&speech()).unwrap();
    assert_eq!(f.cloud.state().uploads[0].language.as_deref(), Some("de"));
}

#[test]
fn opus_is_uploaded_when_ffmpeg_is_there() {
    let Some(ffmpeg) = opus::find_ffmpeg() else {
        eprintln!("ffmpeg not on PATH; skipping");
        return;
    };
    let mut f = Fixture::new();
    f.config.upload_format = CloudUploadFormat::Opus;
    f.trial().unwrap();
    let session = Session::with(&f.config, DEVICE.into(), f.token_path(), Some(ffmpeg)).unwrap();
    session.transcribe(&speech()).unwrap();
    // A broken ffmpeg falls back to WAV rather than failing the dictation.
    let broken = Session::with(
        &f.config,
        DEVICE.into(),
        f.token_path(),
        Some("/nonexistent/ffmpeg".into()),
    )
    .unwrap();
    broken.transcribe(&speech()).unwrap();
    let kinds: Vec<_> = f.cloud.state().uploads.iter().map(|u| u.kind).collect();
    assert_eq!(kinds, ["ogg", "wav"]);
}

#[test]
fn usage_reads_the_allowance() {
    let f = Fixture::new();
    f.trial().unwrap();
    let usage = f.session().usage().unwrap();
    assert_eq!(usage.monthly_audio_seconds, Some(9600.0));
    assert_eq!(usage.remaining_audio_seconds, Some(9538.5));
}

#[test]
fn an_unreachable_service_is_a_network_error() {
    let f = Fixture::new();
    f.trial().unwrap();
    let dead = VoxtypeCloudConfig {
        endpoint: Some("http://127.0.0.1:9".into()),
        ..f.config.clone()
    };
    let err = Session::with(&dead, DEVICE.into(), f.token_path(), None)
        .unwrap()
        .transcribe(&speech())
        .unwrap_err();
    assert!(matches!(err, CloudError::Network { .. }), "{err}");
}

#[test]
fn the_license_key_goes_only_to_an_endpoint_the_user_allowed() {
    let f = Fixture::new();
    f.trial().unwrap();
    let pasted = VoxtypeCloudConfig {
        allow_custom_endpoint: false,
        ..f.config.clone()
    };
    let err = Session::with(&pasted, DEVICE.into(), f.token_path(), None)
        .err()
        .expect("a custom endpoint without the opt-in is refused");
    assert!(matches!(err, CloudError::Config(_)), "{err}");
    let message = err.to_string();
    assert!(message.contains("allow_custom_endpoint"), "{message}");
    assert!(message.contains(&f.cloud.endpoint), "{message}");
    assert!(
        crate::cloud::start_trial(&pasted).is_err(),
        "nor does a trial start against it"
    );

    // The official endpoint needs no opt-in.
    let official = VoxtypeCloudConfig::default();
    assert!(check_endpoint_allowed(&official).is_ok());

    // The opt-in never relaxes HTTPS: plain HTTP only on loopback.
    let plain = VoxtypeCloudConfig {
        endpoint: Some("http://cloud.example".into()),
        allow_custom_endpoint: true,
        ..Default::default()
    };
    let err = Session::with(&plain, DEVICE.into(), f.token_path(), None)
        .err()
        .expect("plain HTTP off loopback is refused");
    assert!(err.to_string().contains("HTTPS"), "{err}");
}

#[test]
fn without_a_cache_path_the_token_stays_in_memory() {
    let f = Fixture::new();
    f.trial().unwrap();
    let session = Session::with(&f.config, DEVICE.into(), None, None).unwrap();
    assert_eq!(
        session.transcribe(&speech()).unwrap(),
        "hello from the cloud"
    );
    assert_eq!(
        session.transcribe(&speech()).unwrap(),
        "hello from the cloud"
    );
}

#[test]
fn a_model_busy_for_a_moment_is_retried_once() {
    let f = Fixture::new();
    f.trial().unwrap();
    f.cloud
        .state()
        .scripted
        .push_back((503, "model_busy", Some(5)));
    let session = f.session().with_sleep(|_| {});
    assert_eq!(
        session.transcribe(&speech()).unwrap(),
        "hello from the cloud"
    );
    assert_eq!(f.cloud.state().count("POST /v1/audio/transcriptions"), 2);

    // Busy twice in a row: reported after the one retry.
    f.cloud
        .state()
        .scripted
        .extend([(503, "model_busy", Some(5)), (503, "model_busy", Some(5))]);
    let err = session.transcribe(&speech()).unwrap_err();
    assert!(
        matches!(err, CloudError::Busy { ref code, .. } if code == "model_busy"),
        "{err}"
    );
    assert_eq!(f.cloud.state().count("POST /v1/audio/transcriptions"), 4);
}

#[test]
fn a_long_wait_is_reported_not_waited_out() {
    let f = Fixture::new();
    f.trial().unwrap();
    let session = f.session().with_sleep(|_| panic!("must not wait"));
    for (code, retry, says) in [
        ("upstream_busy", 30, "in 30 s"),
        ("service_busy", 42, "in 42 s"),
    ] {
        f.cloud.state().scripted.push_back((503, code, Some(retry)));
        let err = session.transcribe(&speech()).unwrap_err();
        assert_eq!(err.retry_after(), Some(retry));
        assert!(err.is_temporary());
        assert!(err.to_string().contains(says), "{code}: {err}");
    }
}

#[test]
fn the_daily_cap_is_reported_with_its_reset() {
    let f = Fixture::new();
    f.trial().unwrap();
    f.cloud
        .state()
        .scripted
        .push_back((429, "daily_cap_reached", Some(3600)));
    let err = f
        .session()
        .with_sleep(|_| panic!("must not wait"))
        .transcribe(&speech())
        .unwrap_err();
    assert!(matches!(err, CloudError::DailyCapReached { .. }), "{err}");
    assert!(err.to_string().contains("2030-06-1"), "{err}");
    assert!(err.to_string().contains("60 minutes"), "{err}");
}

#[test]
fn full_signups_for_today_write_nothing() {
    let f = Fixture::new();
    f.cloud
        .state()
        .scripted_trials
        .push_back((503, "trial_capacity", Some(3600)));
    let err = f.trial().unwrap_err();
    assert_eq!(err, CloudError::TrialCapacity);
    assert!(!f.key_path().exists());
}

/// Provisioned account keys (`vxk2_<account>_<secret>`) work like trial
/// keys, never leak through Debug, and are never swapped for a trial key.
#[test]
fn an_account_key_is_used_but_never_replaced_by_a_trial() {
    let f = Fixture::new();
    let key = f.cloud.state().provision_account_key(DEVICE);
    store::write_private(&f.key_path(), format!("{key}\n").as_bytes()).unwrap();

    let session = f.session();
    let resolved = session.license().unwrap();
    assert_eq!(resolved.expose(), key);
    let shown = format!("{resolved:?}");
    assert!(!shown.contains(&key) && !shown.contains("vxk2_"), "{shown}");
    assert_eq!(
        session.transcribe(&speech()).unwrap(),
        "hello from the cloud"
    );

    // Revoked: the trial flow reports it rather than registering a trial
    // over the account's key, even in the file voxtype writes.
    f.cloud.state().revoke_everything();
    assert_eq!(f.trial().unwrap_err(), CloudError::Unauthorized);
    assert_eq!(f.cloud.state().count("POST /v1/trial/devices"), 0);
    assert_eq!(
        std::fs::read_to_string(f.key_path()).unwrap().trim_end(),
        key,
        "the account key is left in place"
    );
}

#[test]
fn gigaam_steers_long_recordings_to_whisper_turbo() {
    assert_eq!(
        effective_model_for_samples(GIGAAM_MODEL, 30 * 16_000),
        GIGAAM_MODEL
    );
    assert_eq!(
        effective_model_for_samples(GIGAAM_MODEL, 30 * 16_000 + 1),
        WHISPER_TURBO_MODEL
    );
    assert_eq!(
        effective_model_for_samples(WHISPER_TURBO_MODEL, 60 * 16_000),
        WHISPER_TURBO_MODEL
    );

    let mut f = Fixture::new();
    f.config.model = GIGAAM_MODEL.into();
    f.trial().unwrap();
    let session = f.session();

    // Short clip stays on gigaam-v4.
    session.transcribe(&speech()).unwrap();
    // Clip longer than 30 s steers to whisper-large-v3-turbo.
    let long_clip = vec![0.01_f32; 31 * 16_000];
    session.transcribe(&long_clip).unwrap();

    let models: Vec<String> = f
        .cloud
        .state()
        .uploads
        .iter()
        .map(|u| u.model.clone())
        .collect();
    assert_eq!(
        models,
        vec![GIGAAM_MODEL.to_string(), WHISPER_TURBO_MODEL.to_string()]
    );
}
