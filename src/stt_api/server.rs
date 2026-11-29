//! The HTTP server: routing, request guards, the queue and the transcription
//! itself.

use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::StreamExt;
use http_body_util::{BodyStream, Full};
use hyper::body::Incoming;
use hyper::header::{
    HeaderValue, AUTHORIZATION, CONNECTION, CONTENT_LENGTH, CONTENT_TYPE, HOST, ORIGIN,
    RETRY_AFTER, WWW_AUTHENTICATE,
};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::json;
use tokio::sync::Semaphore;

use super::form;
use super::response::{self, Transcript};
use super::{audio, ApiError, ApiKey, Backend, BusyReason, Lease, ModelInfo, WHISPER_1};
use crate::config::ApiConfig;
use crate::transcribe::{RequestHints, TimedSegment, Transcriber};

/// Open connections beyond this are closed on accept.
const MAX_CONNECTIONS: usize = 64;
/// A client that has not finished sending its headers by now is dropped.
const HEADER_TIMEOUT: Duration = Duration::from_secs(15);
/// A client that has not finished uploading by now gets 408.
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(120);
/// `Retry-After` while a dictation is under way: dictations take seconds.
const RETRY_AFTER_DICTATION: u64 = 2;
/// `Retry-After` while a meeting runs: meetings take most of an hour.
const RETRY_AFTER_MEETING: u64 = 30;
/// `Retry-After` when the queue is full.
const RETRY_AFTER_QUEUE_FULL: u64 = 1;

/// Limits and policy for one server.
#[derive(Debug, Clone)]
pub struct ServeOptions {
    pub max_upload_bytes: u64,
    pub max_audio_secs: u32,
    pub max_queued_requests: usize,
    /// Refuse requests whose `Host` is not a loopback name, so a web page
    /// cannot reach a loopback-only API through DNS rebinding.
    pub loopback_only: bool,
    /// Where ffmpeg comes from, for formats other than WAV.
    pub ffmpeg: Ffmpeg,
    /// The bearer key every request but `/healthz` must carry, if any.
    pub api_key: Option<ApiKey>,
}

impl ServeOptions {
    pub fn from_config(api: &ApiConfig) -> Self {
        Self {
            max_upload_bytes: api.max_upload_bytes(),
            max_audio_secs: api.max_audio_secs.max(1),
            max_queued_requests: api.max_queued_requests as usize,
            loopback_only: api.is_loopback(),
            ffmpeg: Ffmpeg::OnPath,
            // Resolved by the caller: a key file that cannot be read must
            // stop the API from starting, which this cannot do.
            api_key: None,
        }
    }
}

/// How the server finds ffmpeg.
#[derive(Debug, Clone, PartialEq)]
pub enum Ffmpeg {
    /// Look it up on PATH for each request, so installing it takes effect
    /// without restarting the daemon.
    OnPath,
    /// Use this binary.
    At(PathBuf),
    /// Decode WAV only.
    Disabled,
}

impl Ffmpeg {
    fn resolve(&self) -> Option<PathBuf> {
        match self {
            Self::OnPath => which::which("ffmpeg").ok(),
            Self::At(path) => Some(path.clone()),
            Self::Disabled => None,
        }
    }
}

/// A running server. Dropping it stops accepting connections.
pub struct ServerHandle {
    local_addr: SocketAddr,
    task: tokio::task::JoinHandle<()>,
}

impl ServerHandle {
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// The listening socket for `[api]`: the one systemd passed when the
/// service was socket-activated, else a fresh bind of `host:port`.
pub fn adopt_or_bind(api: &ApiConfig) -> std::io::Result<(tokio::net::TcpListener, bool)> {
    if let Some(listener) = systemd_listener() {
        listener.set_nonblocking(true)?;
        return Ok((tokio::net::TcpListener::from_std(listener)?, true));
    }
    let ip: IpAddr = api.host_ip().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "[api] host = {:?} is not an IP address. Use 127.0.0.1, ::1 or the address of \
                 an interface.",
                api.host
            ),
        )
    })?;
    let listener = std::net::TcpListener::bind((ip, api.port))?;
    listener.set_nonblocking(true)?;
    Ok((tokio::net::TcpListener::from_std(listener)?, false))
}

/// The first socket from systemd socket activation (`LISTEN_FDS`), when it
/// was passed to this process and is a listening stream socket.
#[cfg(unix)]
fn systemd_listener() -> Option<std::net::TcpListener> {
    use std::os::fd::FromRawFd;
    const SD_LISTEN_FDS_START: libc::c_int = 3;

    let pid: u32 = std::env::var("LISTEN_PID").ok()?.parse().ok()?;
    let fds: u32 = std::env::var("LISTEN_FDS").ok()?.parse().ok()?;
    if pid != std::process::id() || fds < 1 {
        return None;
    }
    let mut accepting: libc::c_int = 0;
    let mut len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
    // SAFETY: getsockopt writes at most `len` bytes into `accepting`.
    let rc = unsafe {
        libc::getsockopt(
            SD_LISTEN_FDS_START,
            libc::SOL_SOCKET,
            libc::SO_ACCEPTCONN,
            (&mut accepting as *mut libc::c_int).cast(),
            &mut len,
        )
    };
    if rc != 0 || accepting == 0 {
        tracing::warn!(
            "systemd passed a socket that is not listening; binding [api] host:port instead"
        );
        return None;
    }
    // systemd passes the socket without close-on-exec. Set it, so engine
    // workers, ffmpeg and the OSD do not inherit the port and hold it open
    // after the daemon exits.
    // SAFETY: fcntl on an fd this process owns; failure is harmless.
    unsafe {
        libc::fcntl(SD_LISTEN_FDS_START, libc::F_SETFD, libc::FD_CLOEXEC);
    }
    // SAFETY: systemd hands this process ownership of fd 3, checked above to
    // be a listening socket, and nothing else in voxtype takes it.
    Some(unsafe { std::net::TcpListener::from_raw_fd(SD_LISTEN_FDS_START) })
}

#[cfg(not(unix))]
fn systemd_listener() -> Option<std::net::TcpListener> {
    None
}

struct Shared {
    options: ServeOptions,
    backend: Arc<dyn Backend>,
    /// One transcription at a time; the permit is held until the engine
    /// returns, even if the client has gone.
    inference: Arc<Semaphore>,
    /// Requests waiting for `inference`.
    waiting: AtomicUsize,
}

/// Serve the API on `listener` until the handle is dropped.
pub fn serve(
    listener: tokio::net::TcpListener,
    options: ServeOptions,
    backend: Arc<dyn Backend>,
) -> std::io::Result<ServerHandle> {
    let local_addr = listener.local_addr()?;
    let shared = Arc::new(Shared {
        options,
        backend,
        inference: Arc::new(Semaphore::new(1)),
        waiting: AtomicUsize::new(0),
    });
    let connections = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let task = tokio::spawn(async move {
        loop {
            let stream = match listener.accept().await {
                Ok((stream, _)) => stream,
                Err(e) => {
                    tracing::debug!("API accept failed: {}", e);
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            let Ok(permit) = connections.clone().try_acquire_owned() else {
                tracing::warn!(
                    "API has {} open connections; closing a new one",
                    MAX_CONNECTIONS
                );
                continue;
            };
            let shared = shared.clone();
            tokio::spawn(async move {
                let _permit = permit;
                let service = hyper::service::service_fn(move |request| {
                    let shared = shared.clone();
                    async move { Ok::<_, Infallible>(handle(request, shared).await) }
                });
                let connection = hyper::server::conn::http1::Builder::new()
                    .timer(TokioTimer::new())
                    .header_read_timeout(HEADER_TIMEOUT)
                    .serve_connection(TokioIo::new(stream), service);
                match connection.without_shutdown().await {
                    Ok(parts) => {
                        // RFC 9112 §9.6: if we replied early (e.g. 413 on an
                        // oversized upload) without reading the full body,
                        // dropping the socket while unread bytes sit in the
                        // kernel buffer sends TCP RST on macOS, aborting the
                        // client's write before it reads the response. Half-
                        // close our write side and briefly drain so the client
                        // can read the response and close cleanly.
                        let mut stream = parts.io.into_inner();
                        let _ = tokio::io::AsyncWriteExt::shutdown(&mut stream).await;
                        let _ = tokio::time::timeout(Duration::from_secs(1), async {
                            let mut buf = [0u8; 8192];
                            let mut drained = 0usize;
                            while drained < 8 * 1024 * 1024 {
                                match tokio::io::AsyncReadExt::read(&mut stream, &mut buf).await {
                                    Ok(0) | Err(_) => break,
                                    Ok(n) => drained += n,
                                }
                            }
                        })
                        .await;
                    }
                    Err(e) => {
                        tracing::debug!("API connection ended: {}", e);
                    }
                }
            });
        }
    });
    Ok(ServerHandle { local_addr, task })
}

type Reply = Response<Full<Bytes>>;

async fn handle(request: Request<Incoming>, shared: Arc<Shared>) -> Reply {
    if let Err(error) = guard(&request, &shared.options) {
        return error_reply(&error);
    }
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    if path != "/healthz" {
        if let Err(error) = authorize(&request, shared.options.api_key.as_ref()) {
            let mut reply = error_reply(&error);
            reply
                .headers_mut()
                .insert(WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
            return reply;
        }
    }
    let result = match (&method, path.as_str()) {
        (&Method::GET, "/healthz") => Ok(json_reply(
            StatusCode::OK,
            json!({ "status": "ok", "auth": shared.options.api_key.is_some() }),
        )),
        (&Method::GET, "/v1/models") => Ok(models(&shared.backend.model())),
        (&Method::GET, p) if p.starts_with("/v1/models/") => {
            model(&shared.backend.model(), &p["/v1/models/".len()..])
        }
        (&Method::POST, "/v1/audio/transcriptions") => transcribe(request, &shared).await,
        (_, "/healthz" | "/v1/models" | "/v1/audio/transcriptions") => Err(ApiError::invalid(
            None,
            "method_not_allowed",
            format!("{} is not supported on {}.", method, path),
        )
        .with_status(StatusCode::METHOD_NOT_ALLOWED)),
        _ => Err(ApiError::invalid(
            None,
            "unknown_url",
            format!("Unknown request URL: {} {}.", method, path),
        )
        .with_status(StatusCode::NOT_FOUND)),
    };
    result.unwrap_or_else(|error| error_reply(&error))
}

/// Refuse requests made by web pages. Browsers send `Origin` on every
/// cross-origin POST, and a page could otherwise make this machine
/// transcribe on its behalf. On a loopback-only API, also refuse a `Host`
/// that is not a loopback name, which is how DNS rebinding reaches it.
fn guard(request: &Request<Incoming>, options: &ServeOptions) -> Result<(), ApiError> {
    let forbidden = |message: &str| {
        ApiError::invalid(None, "forbidden", message).with_status(StatusCode::FORBIDDEN)
    };
    if request.headers().contains_key(ORIGIN) {
        return Err(forbidden(
            "Requests from web pages are not accepted. Call the API from a program instead.",
        ));
    }
    if options.loopback_only {
        if let Some(host) = request.headers().get(HOST) {
            if !host.to_str().is_ok_and(is_loopback_host) {
                return Err(forbidden(
                    "This API only answers requests addressed to localhost, 127.0.0.1 or [::1].",
                ));
            }
        }
    }
    Ok(())
}

/// With a key configured, require `Authorization: Bearer <key>`. The
/// comparison is constant-time; see [`ApiKey::matches`].
fn authorize(request: &Request<Incoming>, key: Option<&ApiKey>) -> Result<(), ApiError> {
    let Some(key) = key else {
        return Ok(());
    };
    let unauthorized = |message: &str| {
        ApiError::invalid(None, "invalid_api_key", message).with_status(StatusCode::UNAUTHORIZED)
    };
    let header = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| {
            unauthorized(
                "You didn't provide an API key. This server requires one in an \
                 `Authorization: Bearer <key>` header.",
            )
        })?;
    let presented = header
        .split_once(' ')
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, token)| token.trim())
        .ok_or_else(|| unauthorized("The Authorization header must be `Bearer <key>`."))?;
    if key.matches(presented) {
        Ok(())
    } else {
        Err(unauthorized("Incorrect API key provided."))
    }
}

/// Whether a `Host` header names this machine: `localhost`, a 127/8
/// address or `[::1]`, with or without a port.
fn is_loopback_host(host: &str) -> bool {
    let name = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host.rsplit_once(':').map_or(host, |(name, _)| name)
    };
    name.eq_ignore_ascii_case("localhost")
        || name.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn model_object(id: &str) -> serde_json::Value {
    json!({ "id": id, "object": "model", "created": 0, "owned_by": "voxtype" })
}

fn model_ids(model: &ModelInfo) -> Vec<&str> {
    let mut ids = vec![model.id.as_str()];
    if model.id != WHISPER_1 {
        ids.push(WHISPER_1);
    }
    ids
}

fn models(model: &ModelInfo) -> Reply {
    let data: Vec<_> = model_ids(model).into_iter().map(model_object).collect();
    json_reply(StatusCode::OK, json!({ "object": "list", "data": data }))
}

fn model(model: &ModelInfo, id: &str) -> Result<Reply, ApiError> {
    if model_ids(model).contains(&id) {
        Ok(json_reply(StatusCode::OK, model_object(id)))
    } else {
        Err(ApiError::invalid(
            Some("model"),
            "model_not_found",
            format!(
                "The model '{}' does not exist. This server lists '{}' and '{}'.",
                id, model.id, WHISPER_1
            ),
        )
        .with_status(StatusCode::NOT_FOUND))
    }
}

/// Decrements the waiting count when a queued request leaves the queue,
/// served, refused or abandoned.
struct WaitSlot<'a>(&'a AtomicUsize);

impl Drop for WaitSlot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

async fn transcribe(request: Request<Incoming>, shared: &Shared) -> Result<Reply, ApiError> {
    let options = &shared.options;
    let declared = request
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    if declared.is_some_and(|len| len > options.max_upload_bytes + 128 * 1024) {
        return Err(form::too_large(options.max_upload_bytes));
    }
    let boundary = form::boundary(
        request
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
    )?;
    let body = BodyStream::new(request.into_body()).filter_map(|frame| async move {
        match frame {
            Ok(frame) => frame.into_data().ok().map(Ok),
            Err(e) => Some(Err(e)),
        }
    });
    let form = tokio::time::timeout(
        UPLOAD_TIMEOUT,
        form::parse(boundary, body, options.max_upload_bytes),
    )
    .await
    .map_err(|_| {
        ApiError::invalid(
            None,
            "request_timeout",
            "The upload did not finish in time.",
        )
        .with_status(StatusCode::REQUEST_TIMEOUT)
    })??;

    let samples =
        audio::decode(form.file, options.max_audio_secs, options.ffmpeg.resolve()).await?;
    let duration_secs = samples.len() as f32 / 16_000.0;

    let permit = match shared.inference.clone().try_acquire_owned() {
        Ok(permit) => permit,
        Err(_) => {
            let ahead = shared.waiting.fetch_add(1, Ordering::SeqCst);
            let _slot = WaitSlot(&shared.waiting);
            if ahead >= options.max_queued_requests {
                return Err(ApiError {
                    status: StatusCode::TOO_MANY_REQUESTS,
                    message: format!(
                        "{} request(s) are already waiting for the model. Retry shortly, or raise \
                         [api] max_queued_requests.",
                        ahead
                    ),
                    kind: "requests",
                    param: None,
                    code: "rate_limit_exceeded",
                    retry_after: Some(RETRY_AFTER_QUEUE_FULL),
                });
            }
            shared
                .inference
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| unavailable("the server is shutting down"))?
        }
    };

    let engine = match shared.backend.lease().await {
        Lease::Ready(engine) => Engine::Resident(engine),
        Lease::Load(config) => Engine::Load(config),
        Lease::Busy(BusyReason::Dictation) => {
            return Err(ApiError::server(
                StatusCode::SERVICE_UNAVAILABLE,
                "engine_busy",
                "Voxtype is taking a dictation. Retry in a few seconds.",
            )
            .retry_after(RETRY_AFTER_DICTATION))
        }
        Lease::Busy(BusyReason::Meeting) => {
            return Err(ApiError::server(
                StatusCode::SERVICE_UNAVAILABLE,
                "meeting_in_progress",
                "Voxtype is transcribing a meeting. The API answers again once it ends.",
            )
            .retry_after(RETRY_AFTER_MEETING))
        }
        Lease::Unavailable(reason) => return Err(unavailable(&reason)),
    };

    let format = form.response_format;
    let hints = form.hints;
    let temperature = hints.temperature.unwrap_or(0.0);
    tracing::info!(
        model = form.model.as_deref().unwrap_or("-"),
        "API transcription of {:.1}s of audio started",
        duration_secs
    );
    let (tx, rx) = tokio::sync::oneshot::channel();
    let backend = Arc::clone(&shared.backend);
    // Run the blocking inference and panic-invalidation guard in a detached
    // task that owns the semaphore permit. If the HTTP client disconnects
    // mid-request and Hyper drops this handler future, the watcher still
    // observes any panic and invalidates the resident engine before releasing
    // the permit for the next request.
    tokio::spawn(async move {
        let _permit = permit;
        let outcome = match tokio::task::spawn_blocking(move || {
            run(engine, &samples, &hints, format.timed())
        })
        .await
        {
            Ok(outcome) => outcome,
            Err(e) => {
                if e.is_panic() {
                    tracing::error!("The engine panicked during an API transcription");
                    backend.engine_panicked();
                }
                Err(ApiError::server(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "engine_panicked",
                    "The transcription engine failed. Check the voxtype log.",
                ))
            }
        };
        let _ = tx.send(outcome);
    });
    let outcome = match rx.await {
        Ok(outcome) => outcome?,
        Err(_) => {
            return Err(ApiError::server(
                StatusCode::INTERNAL_SERVER_ERROR,
                "engine_panicked",
                "The transcription engine failed. Check the voxtype log.",
            ));
        }
    };

    let chars = outcome.text.chars().count();
    tracing::info!(
        "API transcription of {:.1}s of audio finished in {:.2}s ({} chars)",
        duration_secs,
        outcome.elapsed.as_secs_f32(),
        chars
    );
    let transcript = Transcript {
        text: outcome.text,
        segments: outcome.segments,
        duration_secs,
        language: outcome.language,
        temperature,
    };
    let (body, content_type) = response::render(format, &transcript);
    let mut reply = Response::new(Full::new(Bytes::from(body)));
    reply
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    Ok(reply)
}

enum Engine {
    Resident(Arc<dyn Transcriber>),
    Load(Box<crate::config::Config>),
}

struct Outcome {
    text: String,
    segments: Vec<TimedSegment>,
    language: Option<String>,
    elapsed: Duration,
}

fn run(
    engine: Engine,
    samples: &[f32],
    hints: &RequestHints,
    timed: bool,
) -> Result<Outcome, ApiError> {
    let started = Instant::now();
    let engine: Arc<dyn Transcriber> = match engine {
        Engine::Resident(engine) => engine,
        Engine::Load(config) => crate::transcribe::create_transcriber(&config)
            .map(Arc::from)
            .map_err(|e| unavailable(&e.to_string()))?,
    };
    let failed = |e: crate::error::TranscribeError| {
        let message = match &e {
            crate::error::TranscribeError::RemoteError(_) => {
                tracing::warn!("Upstream transcription error during API request: {}", e);
                "Transcription failed: upstream transcription service returned an error. Check the voxtype log."
                    .to_string()
            }
            _ => format!("Transcription failed: {}", e),
        };
        ApiError::server(
            StatusCode::INTERNAL_SERVER_ERROR,
            "transcription_failed",
            message,
        )
    };
    let (text, segments) = if timed {
        let segments: Vec<TimedSegment> = engine
            .transcribe_timed_with_hints(samples, hints)
            .map_err(failed)?
            .into_iter()
            .filter(|s| !s.text.trim().is_empty())
            .collect();
        let joined = segments
            .iter()
            .map(|s| s.text.trim())
            .collect::<Vec<_>>()
            .join(" ");
        (joined, segments)
    } else {
        let text = engine
            .transcribe_with_hints(samples, hints)
            .map_err(failed)?;
        (text.trim().to_string(), Vec::new())
    };
    let language = hints
        .language
        .clone()
        .or_else(|| engine.last_detected_language());
    Ok(Outcome {
        text,
        segments,
        language,
        elapsed: started.elapsed(),
    })
}

fn unavailable(reason: &str) -> ApiError {
    ApiError::server(
        StatusCode::SERVICE_UNAVAILABLE,
        "model_unavailable",
        format!("The transcription model is not available: {}", reason),
    )
}

fn json_reply(status: StatusCode, value: serde_json::Value) -> Reply {
    let mut reply = Response::new(Full::new(Bytes::from(value.to_string())));
    *reply.status_mut() = status;
    reply
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    reply
}

fn error_reply(error: &ApiError) -> Reply {
    let mut reply = Response::new(Full::new(Bytes::from(error.body())));
    *reply.status_mut() = error.status;
    let headers = reply.headers_mut();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    // Error replies may arrive before the request body is consumed (401, 403,
    // 413), so tell HTTP/1.1 clients not to pool and reuse the connection.
    headers.insert(CONNECTION, HeaderValue::from_static("close"));
    if let Some(secs) = error.retry_after {
        headers.insert(RETRY_AFTER, HeaderValue::from(secs));
    }
    reply
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_hosts() {
        for host in [
            "localhost",
            "localhost:8573",
            "LOCALHOST:1",
            "127.0.0.1",
            "127.0.0.1:8573",
            "127.1.2.3:80",
            "[::1]",
            "[::1]:8573",
        ] {
            assert!(is_loopback_host(host), "{host}");
        }
        for host in [
            "evil.example",
            "evil.example:8573",
            "192.168.1.2:8573",
            "localhost.evil.example",
            "[::2]:8573",
            "",
        ] {
            assert!(!is_loopback_host(host), "{host}");
        }
    }

    #[test]
    fn whisper_1_is_listed_once() {
        let model = ModelInfo {
            id: "base.en".into(),
            engine: "whisper".into(),
        };
        assert_eq!(model_ids(&model), ["base.en", "whisper-1"]);
        let model = ModelInfo {
            id: "whisper-1".into(),
            engine: "whisper".into(),
        };
        assert_eq!(model_ids(&model), ["whisper-1"]);
    }
}
