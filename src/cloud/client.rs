//! HTTP calls to Voxtype Cloud.
//!
//! Blocking, in-process requests with a timeout, the way the other remote
//! engines make theirs: the daemon runs transcription on a blocking thread.
//! Redirects are never followed, so a license key or token is only ever sent
//! to the configured endpoint, and that endpoint must be HTTPS unless it is
//! on this machine.

use serde::Deserialize;
use std::net::IpAddr;
use std::time::Duration;

/// Longest server message that reaches an error or the log.
const DETAIL_LIMIT: usize = 300;

/// Why a cloud call failed, worded for the person who has to act on it.
/// Never holds a key or token.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CloudError {
    #[error("{0}")]
    Config(String),
    #[error(transparent)]
    DeviceId(#[from] super::device::DeviceIdError),
    #[error("No Voxtype Cloud license key on this computer. Start the free tier with `voxtype cloud trial`, or set VOXTYPE_CLOUD_LICENSE_KEY or [voxtype-cloud] license_key_file.")]
    NoLicense,
    #[error("{0}")]
    Key(String),
    #[error("Cannot reach Voxtype Cloud at {endpoint}: {reason}")]
    Network { endpoint: String, reason: String },
    #[error("Voxtype Cloud did not accept the license key; it may have been revoked or replaced. Run `voxtype cloud trial` again, or check the key.")]
    Unauthorized,
    #[error("This month's Voxtype Cloud minutes are used up{}. Dictate with a local model until then: voxtype setup model", resets_at.as_deref().map(|r| format!(" (they reset {})", local_time(r))).unwrap_or_default())]
    MonthlyCapReached { resets_at: Option<String> },
    /// The free tier's daily limit (60 minutes of audio per device per day).
    #[error("Today's Voxtype Cloud minutes are used up: the free tier allows 60 minutes of audio a day{}. Dictate with a local model until then: voxtype setup model", resets_at.as_deref().map(|r| format!(", and they reset {}", local_time(r))).unwrap_or_default())]
    DailyCapReached { resets_at: Option<String> },
    /// The service could not take the request now: `code` says why
    /// (`service_busy`, `upstream_busy`, `model_busy`, ...), `retry_after`
    /// when to try again.
    #[error("{}", busy_message(code, message, *retry_after))]
    Busy {
        code: String,
        message: String,
        retry_after: Option<u64>,
    },
    #[error(
        "Voxtype Cloud is not taking new free-tier signups right now. Use a local model: voxtype setup model"
    )]
    TrialsClosed,
    /// Today's new free-tier signups are used up (`trial_capacity`).
    #[error("Voxtype Cloud has reached today's limit for new free-tier signups. Try again tomorrow, and dictate with a local model until then: voxtype setup model")]
    TrialCapacity,
    #[error("Voxtype Cloud's free tier is not available for this computer.")]
    TrialRefused,
    #[error("Voxtype Cloud refused the request ({status} {code}): {message}")]
    Rejected {
        status: u16,
        code: String,
        message: String,
    },
    #[error("Unexpected reply from Voxtype Cloud: {0}")]
    Protocol(String),
    #[error("Cannot save the Voxtype Cloud license key to {path}: {reason}")]
    Store { path: String, reason: String },
}

impl CloudError {
    /// Whether the failure is temporary on the service's side (busy, at
    /// capacity, a daily or monthly limit, or unreachable), as opposed to a
    /// setting or key the user has to fix. A fallback that covers an
    /// unreachable server can cover these too.
    pub fn is_temporary(&self) -> bool {
        matches!(
            self,
            CloudError::Network { .. }
                | CloudError::Busy { .. }
                | CloudError::DailyCapReached { .. }
                | CloudError::MonthlyCapReached { .. }
        )
    }

    /// How long a busy service asked to wait, when it said.
    pub fn retry_after(&self) -> Option<u64> {
        match self {
            CloudError::Busy { retry_after, .. } => *retry_after,
            _ => None,
        }
    }
}

/// What a busy answer says to the person dictating.
fn busy_message(code: &str, message: &str, retry_after: Option<u64>) -> String {
    let wait = retry_after.map(retry_phrase);
    let again = |fallback: &str| match &wait {
        Some(when) => format!("Try again {when}"),
        None => fallback.to_string(),
    };
    let local = "or dictate with a local model: voxtype setup model";
    match code {
        "model_busy" => format!(
            "The Voxtype Cloud model is busy. {}, {local}",
            again("Try again in a few seconds")
        ),
        "upstream_busy" => format!(
            "Voxtype Cloud is at capacity right now. {}, {local}",
            again("Try again in a minute")
        ),
        "service_busy" => format!(
            "Voxtype Cloud is busy right now. {}, {local}",
            again("Try again shortly")
        ),
        "service_budget_exhausted" => format!(
            "Voxtype Cloud has reached its capacity for today. {}, {local}",
            again("Try again tomorrow")
        ),
        "parallel_limit_exceeded" => format!(
            "Voxtype Cloud is still transcribing another recording from this computer. {}, {local}",
            again("Try again in a moment")
        ),
        _ => {
            let detail = if message.is_empty() {
                String::new()
            } else {
                format!(" ({message})")
            };
            format!(
                "Voxtype Cloud is unavailable right now{detail}. {}, {local}",
                again("Try again shortly")
            )
        }
    }
}

/// "in 5 s", "in about 3 minutes", or "after 19:00" for a long wait.
fn retry_phrase(secs: u64) -> String {
    match secs {
        0..=90 => format!("in {} s", secs.max(1)),
        91..=3600 => format!("in about {} minutes", secs.div_ceil(60)),
        _ => {
            let at = chrono::Local::now() + chrono::Duration::seconds(secs as i64);
            format!("after {}", at.format("%H:%M"))
        }
    }
}

/// An RFC 3339 time from the service in local time: the time alone when it
/// is today, else with the date. Anything that does not parse is shown as
/// it came.
fn local_time(at: &str) -> String {
    let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(at) else {
        return at.to_string();
    };
    let local = parsed.with_timezone(&chrono::Local);
    if local.date_naive() == chrono::Local::now().date_naive() {
        format!("at {}", local.format("%H:%M"))
    } else {
        format!("on {}", local.format("%Y-%m-%d at %H:%M"))
    }
}

/// A newly registered trial.
#[derive(Clone, Deserialize)]
pub struct TrialGrant {
    pub license_key: String,
    pub token: String,
    pub expires_at: u64,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub monthly_audio_seconds: Option<f64>,
}

impl std::fmt::Debug for TrialGrant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrialGrant")
            .field("expires_at", &self.expires_at)
            .field("model", &self.model)
            .field("monthly_audio_seconds", &self.monthly_audio_seconds)
            .finish_non_exhaustive()
    }
}

/// An inference token from the exchange.
#[derive(Clone, Deserialize)]
pub struct IssuedToken {
    pub token: String,
    pub expires_at: u64,
}

impl std::fmt::Debug for IssuedToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IssuedToken")
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

/// `GET /v1/usage`.
#[derive(Debug, Clone, Deserialize, serde::Serialize, PartialEq)]
pub struct Usage {
    pub month: String,
    pub audio_seconds_used: f64,
    pub monthly_audio_seconds: Option<f64>,
    pub remaining_audio_seconds: Option<f64>,
    pub resets_at: String,
}

/// One recording, encoded for upload.
#[derive(Debug, Clone)]
pub struct Upload {
    pub bytes: Vec<u8>,
    pub kind: UploadKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadKind {
    Opus,
    Wav,
}

impl UploadKind {
    fn filename(self) -> &'static str {
        match self {
            UploadKind::Opus => "audio.ogg",
            UploadKind::Wav => "audio.wav",
        }
    }
    fn content_type(self) -> &'static str {
        match self {
            UploadKind::Opus => "audio/ogg",
            UploadKind::Wav => "audio/wav",
        }
    }
}

/// A client for one endpoint.
pub struct CloudClient {
    base: String,
    agent: ureq::Agent,
}

impl CloudClient {
    pub fn new(endpoint: &str, timeout: Duration) -> Result<Self, CloudError> {
        let base = checked_base(endpoint)?;
        let agent = crate::http::agent_builder_for_url(&base)
            .timeout(timeout)
            .timeout_connect(Duration::from_secs(10).min(timeout))
            .redirects(0)
            .user_agent(concat!("voxtype/", env!("CARGO_PKG_VERSION")))
            .build();
        Ok(Self { base, agent })
    }

    /// The normalized base URL, which also tags cached tokens.
    pub fn base(&self) -> &str {
        &self.base
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// `POST /v1/trial/devices` with the device ID and no challenge.
    pub fn register_trial(&self, device_id: &str) -> Result<TrialGrant, CloudError> {
        let reply = self
            .agent
            .post(&self.url("/v1/trial/devices"))
            .set("Content-Type", "application/json")
            .send_string(&serde_json::json!({ "device_id": device_id }).to_string());
        let body = self.expect_ok(reply, Call::Trial)?;
        serde_json::from_str(&body).map_err(|e| CloudError::Protocol(format!("trial reply: {e}")))
    }

    /// `POST /v1/auth/token`: trade the license key for an inference token.
    pub fn exchange(&self, license_key: &str, device_id: &str) -> Result<IssuedToken, CloudError> {
        let reply = self
            .agent
            .post(&self.url("/v1/auth/token"))
            .set("Authorization", &format!("Bearer {license_key}"))
            .set("Content-Type", "application/json")
            .send_string(&serde_json::json!({ "device_id": device_id }).to_string());
        let body = self.expect_ok(reply, Call::Exchange)?;
        serde_json::from_str(&body).map_err(|e| CloudError::Protocol(format!("token reply: {e}")))
    }

    /// `POST /v1/audio/transcriptions`, `response_format=json`. Returns the
    /// trimmed text.
    pub fn transcribe(
        &self,
        token: &str,
        upload: &Upload,
        model: &str,
        language: Option<&str>,
    ) -> Result<String, CloudError> {
        let (content_type, body) = multipart(upload, model, language);
        let reply = self
            .agent
            .post(&self.url("/v1/audio/transcriptions"))
            .set("Authorization", &format!("Bearer {token}"))
            .set("Content-Type", &content_type)
            .send_bytes(&body);
        let body = self.expect_ok(reply, Call::Transcribe)?;
        #[derive(Deserialize)]
        struct Reply {
            text: String,
        }
        let reply: Reply = serde_json::from_str(&body)
            .map_err(|e| CloudError::Protocol(format!("transcription reply: {e}")))?;
        Ok(reply.text.trim().to_string())
    }

    /// `GET /v1/usage`: this month's audio against the allowance.
    pub fn usage(&self, token: &str) -> Result<Usage, CloudError> {
        let reply = self
            .agent
            .get(&self.url("/v1/usage"))
            .set("Authorization", &format!("Bearer {token}"))
            .call();
        let body = self.expect_ok(reply, Call::Usage)?;
        serde_json::from_str(&body).map_err(|e| CloudError::Protocol(format!("usage reply: {e}")))
    }

    fn expect_ok(
        &self,
        reply: Result<ureq::Response, ureq::Error>,
        call: Call,
    ) -> Result<String, CloudError> {
        match reply {
            Ok(response) if (200..300).contains(&response.status()) => response
                .into_string()
                .map_err(|e| CloudError::Protocol(format!("reading the reply: {e}"))),
            Ok(response) => Err(CloudError::Protocol(format!(
                "status {} (redirects are not followed)",
                response.status()
            ))),
            Err(ureq::Error::Status(status, response)) => {
                let retry_after = response
                    .header("Retry-After")
                    .and_then(|v| v.trim().parse::<u64>().ok());
                let body = response.into_string().unwrap_or_default();
                Err(classify(call, status, retry_after, &body))
            }
            Err(ureq::Error::Transport(transport)) => Err(CloudError::Network {
                endpoint: self.base.clone(),
                reason: transport.to_string(),
            }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Call {
    Trial,
    Exchange,
    Transcribe,
    Usage,
}

#[derive(Default, Deserialize)]
struct ErrorBody {
    #[serde(default)]
    message: String,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    resets_at: Option<String>,
}

fn classify(call: Call, status: u16, retry_after: Option<u64>, body: &str) -> CloudError {
    #[derive(Deserialize)]
    struct Envelope {
        error: ErrorBody,
    }
    let error = serde_json::from_str::<Envelope>(body)
        .map(|e| e.error)
        .unwrap_or_default();
    let code = error.code.clone().unwrap_or_default();
    let message: String = error.message.chars().take(DETAIL_LIMIT).collect();
    match (call, status, code.as_str()) {
        (Call::Trial, 503, "trial_capacity") => CloudError::TrialCapacity,
        (Call::Trial, 404, _) => CloudError::TrialsClosed,
        (Call::Trial, 403, _) => CloudError::TrialRefused,
        (Call::Trial, 400, "invalid_turnstile_token") => CloudError::TrialsClosed,
        (_, 401, _) => CloudError::Unauthorized,
        (_, 429, "monthly_cap_reached") => CloudError::MonthlyCapReached {
            resets_at: error.resets_at,
        },
        (_, 429, "daily_cap_reached") => CloudError::DailyCapReached {
            resets_at: error.resets_at,
        },
        (_, 429 | 503, _) => CloudError::Busy {
            code: if code.is_empty() {
                format!("status_{status}")
            } else {
                code
            },
            message,
            retry_after,
        },
        _ => CloudError::Rejected {
            status,
            code: if code.is_empty() { "-".into() } else { code },
            message,
        },
    }
}

/// Whether `endpoint` is Voxtype Cloud's own service
/// ([`VOXTYPE_CLOUD_DEFAULT_ENDPOINT`]), the only place a license key goes
/// unless the user allowed another. Exact: HTTPS, that host, the default
/// port, and no path beyond the `/v1` every request adds.
///
/// [`VOXTYPE_CLOUD_DEFAULT_ENDPOINT`]: crate::config::VOXTYPE_CLOUD_DEFAULT_ENDPOINT
pub fn is_official_endpoint(endpoint: &str) -> bool {
    let official = reqwest::Url::parse(crate::config::VOXTYPE_CLOUD_DEFAULT_ENDPOINT)
        .expect("the default endpoint is a URL");
    let Ok(url) = reqwest::Url::parse(endpoint.trim()) else {
        return false;
    };
    url.scheme() == "https"
        && url.host_str() == official.host_str()
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && matches!(url.path(), "/" | "/v1" | "/v1/")
}

/// The base URL, refused unless it is HTTPS or plain HTTP on a loopback
/// address (testing). A trailing `/` or `/v1` is dropped, since every path
/// carries its own `/v1`.
fn checked_base(endpoint: &str) -> Result<String, CloudError> {
    let endpoint = endpoint.trim();
    let url = reqwest::Url::parse(endpoint).map_err(|e| {
        CloudError::Config(format!(
            "Invalid [voxtype-cloud] endpoint '{endpoint}': {e}"
        ))
    })?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(CloudError::Config(
            "[voxtype-cloud] endpoint must not contain credentials".into(),
        ));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(CloudError::Config(
            "[voxtype-cloud] endpoint must not have a query or fragment".into(),
        ));
    }
    let loopback = url.host_str().is_some_and(|host| {
        host.eq_ignore_ascii_case("localhost")
            || host
                .trim_start_matches('[')
                .trim_end_matches(']')
                .parse::<IpAddr>()
                .is_ok_and(|address| address.is_loopback())
    });
    match url.scheme() {
        "https" => {}
        "http" if loopback => {}
        _ => {
            return Err(CloudError::Config(format!(
                "[voxtype-cloud] endpoint must use HTTPS (plain HTTP only on localhost), got: {endpoint}"
            )))
        }
    }
    let base = endpoint.trim_end_matches('/');
    Ok(base.strip_suffix("/v1").unwrap_or(base).to_string())
}

fn multipart(upload: &Upload, model: &str, language: Option<&str>) -> (String, Vec<u8>) {
    let boundary = format!(
        "----VoxtypeCloud{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    let mut body = Vec::with_capacity(upload.bytes.len() + 512);
    let mut field = |name: &str, value: &str| {
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
                .as_bytes(),
        );
    };
    field("model", model);
    if let Some(language) = language {
        field("language", language);
    }
    field("response_format", "json");
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n",
            upload.kind.filename(),
            upload.kind.content_type()
        )
        .as_bytes(),
    );
    body.extend_from_slice(&upload.bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coded(code: &str, message: &str) -> String {
        serde_json::json!({ "error": { "message": message, "type": "api_error", "code": code } })
            .to_string()
    }

    #[test]
    fn each_busy_code_says_what_happened_and_when_to_try_again() {
        let say = |status, code: &str, retry| {
            let err = classify(Call::Transcribe, status, retry, &coded(code, "server text"));
            assert!(err.is_temporary(), "{code}: {err}");
            assert!(err.to_string().contains("local model"), "{code}: {err}");
            err.to_string()
        };
        let model = say(503, "model_busy", Some(5));
        assert!(
            model.contains("model is busy") && model.contains("in 5 s"),
            "{model}"
        );
        let upstream = say(503, "upstream_busy", Some(30));
        assert!(
            upstream.contains("at capacity") && upstream.contains("in 30 s"),
            "{upstream}"
        );
        let service = say(503, "service_busy", Some(42));
        assert!(
            service.contains("busy right now") && service.contains("in 42 s"),
            "{service}"
        );
        let parallel = say(429, "parallel_limit_exceeded", None);
        assert!(parallel.contains("another recording"), "{parallel}");
        let unknown = say(503, "something_new", Some(300));
        assert!(
            unknown.contains("server text") && unknown.contains("about 5 minutes"),
            "{unknown}"
        );
        // A long wait reads as a time of day, not seconds.
        let budget = say(503, "service_budget_exhausted", Some(7 * 3600));
        assert!(
            budget.contains("for today") && budget.contains("after "),
            "{budget}"
        );
        assert_eq!(
            classify(Call::Transcribe, 503, Some(5), &coded("model_busy", "")).retry_after(),
            Some(5)
        );
    }

    #[test]
    fn the_daily_cap_names_the_limit_and_the_reset_time() {
        let body = serde_json::json!({ "error": { "message": "m", "type": "rate_limit_error",
            "code": "daily_cap_reached", "resets_at": "2026-12-01T00:00:00.000Z" } })
        .to_string();
        let err = classify(Call::Transcribe, 429, Some(3600), &body);
        assert_eq!(
            err,
            CloudError::DailyCapReached {
                resets_at: Some("2026-12-01T00:00:00.000Z".into())
            }
        );
        let message = err.to_string();
        assert!(message.contains("60 minutes of audio a day"), "{message}");
        assert!(message.contains("reset"), "{message}");
        assert!(
            !message.contains("T00:00:00"),
            "local time, not raw: {message}"
        );
        assert!(message.contains("voxtype setup model"), "{message}");
        assert!(err.is_temporary());
    }

    #[test]
    fn full_signups_for_today_say_try_tomorrow() {
        let err = classify(
            Call::Trial,
            503,
            Some(3600),
            &coded(
                "trial_capacity",
                "New trials are paused until tomorrow (UTC).",
            ),
        );
        assert_eq!(err, CloudError::TrialCapacity);
        assert!(err.to_string().contains("Try again tomorrow"), "{err}");
        assert!(!err.is_temporary(), "nothing to fall back from: no key yet");
        // The same code on another call is just busy.
        assert!(matches!(
            classify(Call::Transcribe, 503, None, &coded("trial_capacity", "")),
            CloudError::Busy { .. }
        ));
    }

    #[test]
    fn service_times_are_shown_in_local_time() {
        assert!(local_time("2030-06-15T12:00:00Z").contains("2030-06-1"));
        assert_eq!(local_time("soon"), "soon");
    }

    #[test]
    fn only_the_service_itself_is_the_official_endpoint() {
        for official in [
            "https://api.voxtype.io",
            "https://api.voxtype.io/",
            "https://api.voxtype.io/v1",
            "https://API.voxtype.io:443/v1/",
            " https://api.voxtype.io ",
        ] {
            assert!(is_official_endpoint(official), "{official}");
        }
        for other in [
            "http://api.voxtype.io",
            "https://api.voxtype.io.example.com",
            "https://api-staging.voxtype.io",
            "https://evil.example/api.voxtype.io",
            "https://api.voxtype.io:8443",
            "https://user@api.voxtype.io",
            "https://api.voxtype.io/proxy",
            "https://api.voxtype.io/?x=1",
            "http://127.0.0.1:8787",
            "not a url",
        ] {
            assert!(!is_official_endpoint(other), "{other}");
        }
    }

    #[test]
    fn endpoints_must_be_https_unless_local() {
        assert_eq!(
            checked_base("https://api.voxtype.io/").unwrap(),
            "https://api.voxtype.io"
        );
        assert_eq!(
            checked_base("https://api.voxtype.io/v1/").unwrap(),
            "https://api.voxtype.io"
        );
        assert_eq!(
            checked_base("http://127.0.0.1:8787").unwrap(),
            "http://127.0.0.1:8787"
        );
        assert_eq!(
            checked_base("http://localhost:8787/v1").unwrap(),
            "http://localhost:8787"
        );
        assert_eq!(
            checked_base("http://[::1]:8787").unwrap(),
            "http://[::1]:8787"
        );
        for bad in [
            "http://api.voxtype.io",
            "http://192.168.1.10:8787",
            "ftp://api.voxtype.io",
            "https://user:pw@api.voxtype.io",
            "https://api.voxtype.io/?x=1",
            "not a url",
        ] {
            assert!(checked_base(bad).is_err(), "{bad}");
        }
    }

    fn body(code: &str, message: &str) -> String {
        serde_json::json!({ "error": { "message": message, "type": "x", "code": code } })
            .to_string()
    }

    #[test]
    fn server_errors_become_actionable_messages() {
        assert_eq!(
            classify(Call::Trial, 404, None, &body("not_found", "Not found.")),
            CloudError::TrialsClosed
        );
        assert_eq!(
            classify(Call::Trial, 403, None, &body("trial_unavailable", "")),
            CloudError::TrialRefused
        );
        assert_eq!(
            classify(Call::Trial, 400, None, &body("invalid_turnstile_token", "")),
            CloudError::TrialsClosed,
            "a deployment that requires the browser challenge has closed the native path"
        );
        assert_eq!(
            classify(Call::Exchange, 401, None, &body("invalid_api_key", "")),
            CloudError::Unauthorized
        );
        assert_eq!(
            classify(Call::Transcribe, 401, None, &body("credential_revoked", "")),
            CloudError::Unauthorized
        );
        let capped = serde_json::json!({ "error": { "message": "m", "type": "rate_limit_error",
            "code": "monthly_cap_reached", "resets_at": "2026-12-01T00:00:00.000Z" } })
        .to_string();
        let err = classify(Call::Transcribe, 429, Some(100), &capped);
        assert_eq!(
            err,
            CloudError::MonthlyCapReached {
                resets_at: Some("2026-12-01T00:00:00.000Z".into())
            }
        );
        assert!(err.to_string().contains("voxtype setup model"));
        assert!(err.is_temporary());
        let busy = classify(
            Call::Transcribe,
            503,
            Some(42),
            &body("service_budget_exhausted", "At capacity."),
        );
        assert_eq!(
            busy,
            CloudError::Busy {
                code: "service_budget_exhausted".into(),
                message: "At capacity.".into(),
                retry_after: Some(42)
            }
        );
        assert!(busy.to_string().contains("Try again in 42 s"), "{busy}");
        assert!(busy.is_temporary());
        assert!(matches!(
            classify(
                Call::Transcribe,
                413,
                None,
                &body("audio_too_long", "Too long.")
            ),
            CloudError::Rejected { status: 413, .. }
        ));
        assert!(matches!(
            classify(Call::Transcribe, 500, None, "<html>"),
            CloudError::Rejected { status: 500, .. }
        ));
        let long = "x".repeat(5_000);
        let CloudError::Rejected { message, .. } =
            classify(Call::Usage, 400, None, &body("c", &long))
        else {
            panic!()
        };
        assert_eq!(message.len(), DETAIL_LIMIT);
    }

    #[test]
    fn multipart_carries_the_contract_fields_and_the_file() {
        let upload = Upload {
            bytes: b"OggS-bytes".to_vec(),
            kind: UploadKind::Opus,
        };
        let (content_type, body) = multipart(&upload, "whisper-large-v3-turbo", Some("en"));
        let text = String::from_utf8_lossy(&body);
        let boundary = content_type
            .strip_prefix("multipart/form-data; boundary=")
            .unwrap();
        assert!(text.contains("name=\"model\"\r\n\r\nwhisper-large-v3-turbo\r\n"));
        assert!(text.contains("name=\"language\"\r\n\r\nen\r\n"));
        assert!(text.contains("name=\"response_format\"\r\n\r\njson\r\n"));
        assert!(text
            .contains("filename=\"audio.ogg\"\r\nContent-Type: audio/ogg\r\n\r\nOggS-bytes\r\n"));
        assert!(text.ends_with(&format!("--{boundary}--\r\n")));
        let (_, body) = multipart(
            &Upload {
                bytes: vec![],
                kind: UploadKind::Wav,
            },
            "m",
            None,
        );
        let text = String::from_utf8_lossy(&body);
        assert!(!text.contains("name=\"language\""));
        assert!(text.contains("filename=\"audio.wav\""));
    }

    #[test]
    fn debug_hides_credentials() {
        // Both key shapes: trial keys and provisioned account keys, which
        // name their account before the secret.
        for license_key in [
            "vxtrial1_0123456789abcdef0123456789abcdef_SECRET",
            "vxk2_acct-42_SECRET",
        ] {
            let grant = TrialGrant {
                license_key: license_key.into(),
                token: "vxt1.SECRET".into(),
                expires_at: 1,
                model: None,
                monthly_audio_seconds: None,
            };
            let shown = format!("{grant:?}");
            assert!(!shown.contains("SECRET"), "{shown}");
            assert!(!shown.contains("acct-42"), "{shown}");
            assert!(!shown.contains("0123456789abcdef"), "{shown}");
        }
        let token = IssuedToken {
            token: "vxt1.SECRET".into(),
            expires_at: 1,
        };
        assert!(!format!("{token:?}").contains("SECRET"));
    }
}
