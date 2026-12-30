//! Voxtype Cloud client: the free tier, credentials and tokens.
//!
//! The flow from "Use the cloud" to the first dictation:
//!
//! 1. The caller shows [`DEVICE_ID_DISCLOSURE`] and, on consent, calls
//!    [`start_trial`]. It derives the app-specific [`device`] ID, registers
//!    it at `POST /v1/trial/devices` (no browser challenge), writes the
//!    returned license key 0600 where the shared key resolver finds it, and
//!    caches the first inference token in a private directory (see
//!    [`store::token_cache_path`]).
//! 2. With `engine = "voxtype-cloud"` (or the download [bridge]), each
//!    recording goes through [`Session::transcribe`]: the cached token, or a
//!    fresh one from `POST /v1/auth/token` when it is about to lapse or the
//!    service answers 401, then the upload, Ogg-Opus when ffmpeg is there.
//!
//! [bridge]: crate::transcribe::bridge

pub mod client;
pub mod device;
pub mod opus;
pub mod plans;
pub mod store;

pub use client::{CloudClient, CloudError, Upload, UploadKind, Usage};
pub use device::DEVICE_ID_DISCLOSURE;
pub use plans::{CloudPlan, PlanAvailability, CLOUD_PLANS};

use crate::config::{CloudUploadFormat, VoxtypeCloudConfig};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use store::CachedToken;

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// What [`start_trial`] did.
#[derive(Debug, Clone, serde::Serialize)]
pub struct TrialStarted {
    /// The trial was registered now (false: a working key was already here).
    pub registered: bool,
    /// Where the license key is.
    pub key_location: String,
    /// The model the trial may use.
    pub model: String,
    /// The monthly allowance in seconds, when the service said.
    pub monthly_audio_seconds: Option<f64>,
    /// The first eight characters of the device ID, for display.
    pub device: String,
}

/// Start Voxtype Cloud's free tier on this computer, for the first-run
/// "Use the cloud" action and `voxtype cloud trial`. Show
/// [`DEVICE_ID_DISCLOSURE`] first: this sends the device ID.
///
/// Blocking. Safe to call again: with a working license key already in place
/// it only renews the token. A trial key the service no longer accepts is
/// replaced by registering again, which keeps the device's usage.
pub fn start_trial(config: &VoxtypeCloudConfig) -> Result<TrialStarted, CloudError> {
    let session = Session::new(config)?;
    let destination = store::license_key_destination(config).ok_or_else(|| {
        CloudError::Config("Cannot find a home directory to keep the license key in".into())
    })?;
    session.start_trial(&destination)
}

/// Refuse an endpoint the license key may not go to: anything but
/// Voxtype Cloud's own service, unless `allow_custom_endpoint` says the
/// user trusts it. HTTPS (plain HTTP only on loopback) is required either
/// way, by [`CloudClient::new`].
pub fn check_endpoint_allowed(config: &VoxtypeCloudConfig) -> Result<(), CloudError> {
    let endpoint = config.endpoint();
    if client::is_official_endpoint(endpoint) || config.allow_custom_endpoint {
        return Ok(());
    }
    Err(CloudError::Config(format!(
        "[voxtype-cloud] endpoint is {endpoint}, not Voxtype Cloud's {official}. That server \
         would receive your license key, so voxtype will not use it unless you allow it: set \
         [voxtype-cloud] allow_custom_endpoint = true (or {env}=1) if you trust it, or remove \
         endpoint to use {official}.",
        official = crate::config::VOXTYPE_CLOUD_DEFAULT_ENDPOINT,
        env = crate::config::VOXTYPE_CLOUD_ALLOW_CUSTOM_ENDPOINT_ENV,
    )))
}

/// How a free-tier key starts: `vxtrial1_<account>_<secret>`. Account keys
/// (`vxk2_<account>_<secret>`) and any other shape are the user's, never
/// replaced by a new trial. Nothing else about a key's shape is assumed.
pub const TRIAL_KEY_PREFIX: &str = "vxtrial1_";

/// The longest Retry-After a recording waits out before trying once more.
pub const SHORT_RETRY_SECS: u64 = 5;

/// Model names used for long-recording and meeting steering on the free tier.
/// GigaAM-v4 drops sentence breaks past roughly 30 seconds, so longer audio
/// and meetings steer to Whisper large-v3-turbo.
pub const GIGAAM_MODEL: &str = "gigaam-v4";
pub const WHISPER_TURBO_MODEL: &str = "whisper-large-v3-turbo";
pub const GIGAAM_MAX_STEER_SECS: usize = 30;
const SAMPLE_RATE_HZ: usize = 16_000;

/// Effective hosted model for a recording of `samples_len` 16 kHz samples.
pub(crate) fn effective_model_for_samples(configured: &str, samples_len: usize) -> &str {
    if configured == GIGAAM_MODEL && samples_len > GIGAAM_MAX_STEER_SECS * SAMPLE_RATE_HZ {
        WHISPER_TURBO_MODEL
    } else {
        configured
    }
}

/// One endpoint, device and set of credential paths.
pub struct Session {
    client: CloudClient,
    config: VoxtypeCloudConfig,
    device_id: String,
    /// `None` keeps the token in memory only.
    token_path: Option<PathBuf>,
    token: Mutex<Option<CachedToken>>,
    ffmpeg: Option<PathBuf>,
    /// How a short retry waits; tests make it instant.
    sleep: fn(std::time::Duration),
}

impl Session {
    /// A session for `config` on this machine.
    pub fn new(config: &VoxtypeCloudConfig) -> Result<Self, CloudError> {
        Self::with(
            config,
            device::device_id()?,
            store::token_cache_path(),
            opus::find_ffmpeg(),
        )
    }

    /// A session with every machine fact supplied, for tests.
    pub fn with(
        config: &VoxtypeCloudConfig,
        device_id: String,
        token_path: impl Into<Option<PathBuf>>,
        ffmpeg: Option<PathBuf>,
    ) -> Result<Self, CloudError> {
        check_endpoint_allowed(config)?;
        let token_path = token_path.into();
        if token_path.is_none() {
            tracing::debug!(
                "No private directory for the Voxtype Cloud token; keeping it in memory"
            );
        }
        Ok(Self {
            client: CloudClient::new(config.endpoint(), config.timeout())?,
            config: config.clone(),
            device_id,
            token_path,
            token: Mutex::new(None),
            ffmpeg,
            sleep: std::thread::sleep,
        })
    }

    /// Wait with `sleep` instead of the clock before a short retry.
    #[cfg(test)]
    pub(crate) fn with_sleep(mut self, sleep: fn(std::time::Duration)) -> Self {
        self.sleep = sleep;
        self
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    pub fn endpoint(&self) -> &str {
        self.client.base()
    }

    /// The license key, from the shared resolver, refused when its file is
    /// not private to this user.
    pub fn license(&self) -> Result<crate::config::credentials::ApiKey, CloudError> {
        use crate::config::credentials::KeyError;
        let key = match self.config.resolve_license_key() {
            Ok(key) => key,
            Err(KeyError::Missing { .. }) => return Err(CloudError::NoLicense),
            // A configured license_key_file that does not exist yet is where
            // a trial writes its key, not a broken setting.
            Err(KeyError::File { path, .. }) if !path.exists() => {
                return Err(CloudError::NoLicense)
            }
            Err(e) => return Err(CloudError::Key(e.to_string())),
        };
        if let Some(path) = key.source.user_file() {
            store::check_private(path).map_err(CloudError::Key)?;
        }
        Ok(key)
    }

    fn start_trial(&self, destination: &Path) -> Result<TrialStarted, CloudError> {
        let summary =
            |registered: bool, location: String, model: Option<String>, seconds| TrialStarted {
                registered,
                key_location: location,
                model: model.unwrap_or_else(|| self.config.model.clone()),
                monthly_audio_seconds: seconds,
                device: device::short(&self.device_id).to_string(),
            };
        match self.license() {
            // A cached token can outlive its key; ask the service.
            Ok(key) => match self.token(true) {
                Ok(_) => return Ok(summary(false, key.source.to_string(), None, None)),
                // Only a trial key in the file voxtype wrote may be replaced;
                // a key the user put in place is theirs to fix.
                Err(CloudError::Unauthorized)
                    if key.expose().starts_with(TRIAL_KEY_PREFIX)
                        && key.source.user_file() == Some(destination) =>
                {
                    tracing::info!(
                        "The stored trial key was not accepted; registering this device again"
                    );
                }
                Err(e) => return Err(e),
            },
            Err(CloudError::NoLicense) => {}
            Err(e) => return Err(e),
        }

        let grant = self.client.register_trial(&self.device_id)?;
        store::write_private(destination, format!("{}\n", grant.license_key).as_bytes()).map_err(
            |e| CloudError::Store {
                path: destination.display().to_string(),
                reason: e.to_string(),
            },
        )?;
        let cached = CachedToken {
            token: grant.token.clone(),
            expires_at: grant.expires_at,
            endpoint: self.endpoint().to_string(),
            device_id: self.device_id.clone(),
            key_tag: store::key_tag(&grant.license_key),
        };
        self.save_token(&cached);
        *self.token.lock().unwrap_or_else(|p| p.into_inner()) = Some(cached);
        tracing::info!(
            "Voxtype Cloud trial registered for device {}; license key saved to {}",
            device::short(&self.device_id),
            destination.display()
        );
        Ok(summary(
            true,
            format!("key file {}", destination.display()),
            grant.model,
            grant.monthly_audio_seconds,
        ))
    }

    /// A token good for a request starting now: the one in memory, the
    /// cached one, or a fresh exchange. `force` skips straight to the
    /// exchange.
    pub fn token(&self, force: bool) -> Result<CachedToken, CloudError> {
        let key = self.license()?;
        let tag = store::key_tag(key.expose());
        let now = now_secs();
        let mut held = self.token.lock().unwrap_or_else(|p| p.into_inner());
        if !force {
            let fits = |t: &CachedToken| {
                t.matches(self.endpoint(), &self.device_id, &tag) && t.usable_at(now)
            };
            if let Some(token) = held.as_ref().filter(|t| fits(t)) {
                return Ok(token.clone());
            }
            if let Some(token) = self
                .token_path
                .as_deref()
                .and_then(|path| store::load_token(path, self.endpoint(), &self.device_id, &tag))
                .filter(|t| fits(t))
            {
                *held = Some(token.clone());
                return Ok(token);
            }
        }
        let issued = self.client.exchange(key.expose(), &self.device_id)?;
        let token = CachedToken {
            token: issued.token,
            expires_at: issued.expires_at,
            endpoint: self.endpoint().to_string(),
            device_id: self.device_id.clone(),
            key_tag: tag,
        };
        self.save_token(&token);
        *held = Some(token.clone());
        tracing::debug!(
            "Voxtype Cloud token renewed, valid until {}",
            token.expires_at
        );
        Ok(token)
    }

    fn forget_token(&self) {
        *self.token.lock().unwrap_or_else(|p| p.into_inner()) = None;
        if let Some(path) = &self.token_path {
            store::clear_token(path);
        }
    }

    fn save_token(&self, token: &CachedToken) {
        if let Some(path) = &self.token_path {
            store::save_token(path, token);
        }
    }

    /// Encode a recording for upload: Ogg-Opus when configured and ffmpeg is
    /// there, WAV otherwise or when ffmpeg fails.
    pub fn encode(&self, samples: &[f32]) -> Upload {
        if self.config.upload_format == CloudUploadFormat::Opus {
            if let Some(ffmpeg) = self.ffmpeg.as_deref() {
                match opus::encode(ffmpeg, samples) {
                    Ok(bytes) => {
                        return Upload {
                            bytes,
                            kind: UploadKind::Opus,
                        }
                    }
                    Err(e) => tracing::warn!("Opus encoding failed, sending WAV: {e}"),
                }
            }
        }
        Upload {
            bytes: wav(samples),
            kind: UploadKind::Wav,
        }
    }

    /// Transcribe one recording. A 401 renews the token once and retries:
    /// tokens expire, and a revoked one is replaced only if the license key
    /// still works.
    ///
    /// A busy answer that asks to wait at most [`SHORT_RETRY_SECS`] (a model
    /// that is busy for a moment) is retried once after that wait, so the
    /// dictation still lands; a longer wait is reported, since the person
    /// is waiting for their text.
    pub fn transcribe(&self, samples: &[f32]) -> Result<String, CloudError> {
        let upload = self.encode(samples);
        let language = self.config.language_code();
        let model = effective_model_for_samples(&self.config.model, samples.len());
        if model != self.config.model {
            tracing::info!(
                "Recording is {:.1}s (> {}s); steering Voxtype Cloud request from {} to {} for sentence punctuation",
                samples.len() as f64 / SAMPLE_RATE_HZ as f64,
                GIGAAM_MAX_STEER_SECS,
                self.config.model,
                model
            );
        }
        let send = |force: bool| -> Result<String, CloudError> {
            let token = self.token(force)?;
            self.client
                .transcribe(&token.token, &upload, model, language)
        };
        let first = match send(false) {
            Err(CloudError::Unauthorized) => {
                self.forget_token();
                send(true)
            }
            other => other,
        };
        match first {
            Err(busy @ CloudError::Busy { .. })
                if busy
                    .retry_after()
                    .is_some_and(|secs| secs <= SHORT_RETRY_SECS) =>
            {
                let wait = busy.retry_after().unwrap_or(1).max(1);
                tracing::info!("{busy} Retrying once in {wait} s");
                (self.sleep)(std::time::Duration::from_secs(wait));
                send(false)
            }
            other => other,
        }
    }

    /// This month's usage, which needs the network.
    pub fn usage(&self) -> Result<Usage, CloudError> {
        let token = self.token(false)?;
        match self.client.usage(&token.token) {
            Err(CloudError::Unauthorized) => {
                self.forget_token();
                self.client.usage(&self.token(true)?.token)
            }
            other => other,
        }
    }
}

/// 16 kHz mono 16-bit PCM WAV.
fn wav(samples: &[f32]) -> Vec<u8> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut buffer = Cursor::new(Vec::with_capacity(44 + samples.len() * 2));
    {
        let mut writer = hound::WavWriter::new(&mut buffer, spec).expect("WAV header into memory");
        for &sample in samples {
            let _ = writer.write_sample((sample.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16);
        }
        let _ = writer.finalize();
    }
    buffer.into_inner()
}

#[cfg(test)]
pub(crate) mod mock;

#[cfg(test)]
mod tests;
