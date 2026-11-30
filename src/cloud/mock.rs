//! A local stand-in for the Voxtype Cloud API, for tests. It speaks the
//! same routes, status codes and error envelopes as the Worker in `cloud/`,
//! and records what clients sent. Never reaches the network.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upload {
    pub kind: &'static str,
    pub model: String,
    pub language: Option<String>,
    pub response_format: String,
}

#[derive(Debug)]
pub struct State {
    pub trials_open: bool,
    /// Answer trial signups like a deployment that requires Turnstile.
    pub require_challenge: bool,
    pub token_ttl: u64,
    pub transcript: String,
    pub monthly_cap_reached: bool,
    pub busy: bool,
    /// Answers the next transcription requests get instead of a
    /// transcript, in order: status, error code, Retry-After.
    pub scripted: std::collections::VecDeque<(u16, &'static str, Option<u64>)>,
    /// The same for trial signups.
    pub scripted_trials: std::collections::VecDeque<(u16, &'static str, Option<u64>)>,
    /// Retry-After for the reply being written.
    retry_after: Option<u64>,
    /// License key -> (device, revoked).
    pub keys: HashMap<String, (String, bool)>,
    /// Token -> expires_at.
    pub tokens: HashMap<String, u64>,
    pub calls: Vec<String>,
    pub uploads: Vec<Upload>,
    /// Every request body the trial endpoint saw.
    pub trial_bodies: Vec<String>,
    next: u64,
}

impl Default for State {
    fn default() -> Self {
        Self {
            trials_open: true,
            require_challenge: false,
            token_ttl: 900,
            transcript: "hello from the cloud".into(),
            monthly_cap_reached: false,
            busy: false,
            scripted: Default::default(),
            scripted_trials: Default::default(),
            retry_after: None,
            keys: HashMap::new(),
            tokens: HashMap::new(),
            calls: Vec::new(),
            uploads: Vec::new(),
            trial_bodies: Vec::new(),
            next: 0,
        }
    }
}

impl State {
    pub fn count(&self, call: &str) -> usize {
        self.calls.iter().filter(|c| c.as_str() == call).count()
    }

    /// Revoke every key and token, the way an operator suspension does.
    pub fn revoke_everything(&mut self) {
        for entry in self.keys.values_mut() {
            entry.1 = true;
        }
        self.tokens.clear();
    }

    /// Invalidate tokens only (a signing-key rotation, say).
    pub fn drop_tokens(&mut self) {
        self.tokens.clear();
    }

    fn mint(&mut self, prefix: &str) -> String {
        self.next += 1;
        format!("{prefix}{:0>40}", self.next)
    }

    /// A trial key the way the service issues them: `vxtrial1_`, the
    /// account's 32 hex characters, `_`, a 43-character secret. 85 in all.
    fn mint_trial_key(&mut self) -> String {
        self.next += 1;
        format!("vxtrial1_{:032x}_{:A>43}", self.next, self.next)
    }

    /// Provision an account key (`vxk2_<account id>_<secret>`) bound to
    /// `device`, the way an operator does for a paying account.
    pub fn provision_account_key(&mut self, device: &str) -> String {
        self.next += 1;
        let key = format!("vxk2_acct{:0>12}_{:B>43}", self.next, self.next);
        self.keys.insert(key.clone(), (device.to_string(), false));
        key
    }
}

pub struct MockCloud {
    pub endpoint: String,
    pub state: Arc<Mutex<State>>,
}

impl MockCloud {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(Mutex::new(State::default()));
        let shared = state.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let shared = shared.clone();
                std::thread::spawn(move || {
                    let _ = serve(stream, &shared);
                });
            }
        });
        Self { endpoint, state }
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn serve(stream: TcpStream, state: &Mutex<State>) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let path = parts.next().unwrap_or_default().to_string();
    let mut headers = HashMap::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header)?;
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let length: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    let bearer = headers
        .get("authorization")
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_string);
    let mut guard = state.lock().unwrap();
    let (status, reply) = route(
        &mut guard,
        &method,
        &path,
        bearer.as_deref(),
        headers
            .get("content-type")
            .map(String::as_str)
            .unwrap_or(""),
        &body,
    );
    let retry_after = guard
        .retry_after
        .take()
        .map(|secs| format!("Retry-After: {secs}\r\n"))
        .unwrap_or_default();
    drop(guard);
    let mut stream = stream;
    write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n{retry_after}Content-Length: {}\r\nConnection: close\r\n\r\n{reply}",
        reply.len()
    )?;
    stream.flush()
}

fn error(status: u16, code: &str) -> (u16, String) {
    (
        status,
        serde_json::json!({ "error": { "message": format!("mock {code}"), "type": "x", "code": code } }).to_string(),
    )
}

fn route(
    state: &mut State,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    content_type: &str,
    body: &[u8],
) -> (u16, String) {
    state.calls.push(format!("{method} {path}"));
    match (method, path) {
        ("POST", "/v1/trial/devices") => {
            state.trial_bodies.push(String::from_utf8_lossy(body).into_owned());
            if let Some((status, code, retry)) = state.scripted_trials.pop_front() {
                state.retry_after = retry;
                return error(status, code);
            }
            if !state.trials_open {
                return error(404, "not_found");
            }
            let json: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
            if state.require_challenge && json.get("turnstile_token").is_none() {
                return error(400, "invalid_turnstile_token");
            }
            let device = json["device_id"].as_str().unwrap_or_default().to_string();
            if device.len() != 64 || !device.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
                return error(400, "invalid_device_id");
            }
            let key = state.mint_trial_key();
            state.keys.insert(key.clone(), (device, false));
            let token = state.mint("vxt1.");
            let expires_at = now() + state.token_ttl;
            state.tokens.insert(token.clone(), expires_at);
            (
                201,
                serde_json::json!({ "license_key": key, "token": token, "token_type": "Bearer",
                    "expires_at": expires_at, "expires_in": state.token_ttl,
                    "model": "whisper-large-v3-turbo", "monthly_audio_seconds": 9600 })
                .to_string(),
            )
        }
        ("POST", "/v1/auth/token") => {
            let json: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
            let device = json["device_id"].as_str().unwrap_or_default();
            match bearer.and_then(|key| state.keys.get(key)) {
                Some((bound, false)) if bound == device => {}
                _ => return error(401, "invalid_api_key"),
            }
            let token = state.mint("vxt1.");
            let expires_at = now() + state.token_ttl;
            state.tokens.insert(token.clone(), expires_at);
            (
                200,
                serde_json::json!({ "token": token, "token_type": "Bearer", "expires_at": expires_at,
                    "expires_in": state.token_ttl })
                .to_string(),
            )
        }
        ("POST", "/v1/audio/transcriptions") => {
            match bearer.and_then(|t| state.tokens.get(t)) {
                Some(&expires) if expires > now() => {}
                _ => return error(401, "invalid_api_key"),
            }
            if let Some((status, code, retry)) = state.scripted.pop_front() {
                state.retry_after = retry;
                if code == "daily_cap_reached" {
                    return (
                        status,
                        serde_json::json!({ "error": { "message": "today used up",
                            "type": "rate_limit_error", "code": code,
                            "resets_at": "2030-06-15T00:00:00.000Z" } })
                        .to_string(),
                    );
                }
                return error(status, code);
            }
            if state.monthly_cap_reached {
                return (
                    429,
                    serde_json::json!({ "error": { "message": "used up", "type": "rate_limit_error",
                        "code": "monthly_cap_reached", "resets_at": "2026-12-01T00:00:00.000Z" } })
                    .to_string(),
                );
            }
            if state.busy {
                return error(503, "service_budget_exhausted");
            }
            let Some(form) = parse_multipart(content_type, body) else {
                return error(400, "invalid_multipart");
            };
            let Some(file) = form.get("file") else {
                return error(400, "missing_file");
            };
            let kind = if file.starts_with(b"OggS") {
                "ogg"
            } else if file.starts_with(b"RIFF") {
                "wav"
            } else {
                return error(400, "invalid_wav");
            };
            let text = |name: &str| form.get(name).map(|v| String::from_utf8_lossy(v).into_owned());
            state.uploads.push(Upload {
                kind,
                model: text("model").unwrap_or_default(),
                language: text("language"),
                response_format: text("response_format").unwrap_or_default(),
            });
            // Same shape as the local STT API (#244): text plus usage.
            (
                200,
                serde_json::json!({ "text": format!(" {} ", state.transcript),
                    "usage": { "type": "duration", "seconds": 1 } })
                .to_string(),
            )
        }
        ("GET", "/v1/usage") => match bearer.and_then(|t| state.tokens.get(t)) {
            Some(&expires) if expires > now() => (
                200,
                serde_json::json!({ "object": "usage", "month": "2026-11", "audio_seconds_used": 61.5,
                    "monthly_audio_seconds": 9600, "remaining_audio_seconds": 9538.5,
                    "resets_at": "2026-12-01T00:00:00.000Z" })
                .to_string(),
            ),
            _ => error(401, "invalid_api_key"),
        },
        _ => error(404, "not_found"),
    }
}

fn parse_multipart(content_type: &str, body: &[u8]) -> Option<HashMap<String, Vec<u8>>> {
    let boundary = content_type.split("boundary=").nth(1)?.trim();
    let delimiter = format!("--{boundary}");
    let mut fields = HashMap::new();
    let mut rest = body;
    loop {
        let start = find(rest, delimiter.as_bytes())? + delimiter.len();
        rest = &rest[start..];
        if rest.starts_with(b"--") {
            return Some(fields);
        }
        rest = rest.strip_prefix(b"\r\n")?;
        let headers_end = find(rest, b"\r\n\r\n")?;
        let headers = String::from_utf8_lossy(&rest[..headers_end]).into_owned();
        let name = headers
            .split("name=\"")
            .nth(1)?
            .split('"')
            .next()?
            .to_string();
        rest = &rest[headers_end + 4..];
        let end = find(rest, format!("\r\n{delimiter}").as_bytes())?;
        fields.insert(name, rest[..end].to_vec());
        rest = &rest[end + 2..];
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}
