//! The local speech-to-text API over real HTTP, with a fake engine.
//!
//! Each test binds its own server on an ephemeral loopback port and talks to
//! it with reqwest, the way any OpenAI client would.

use std::io::Cursor;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use reqwest::multipart::{Form, Part};
use reqwest::StatusCode;
use serde_json::Value;
use voxtype::error::TranscribeError;
use voxtype::stt_api::{
    serve, ApiKey, Backend, BusyReason, Ffmpeg, KeySource, Lease, ModelInfo, ServeOptions,
    ServerHandle,
};
use voxtype::transcribe::{RequestHints, TimedSegment, Transcriber};

/// Answers with fixed text and segments, records the hints it was given,
/// and can be held mid-transcription to test the queue.
#[derive(Default)]
struct FakeEngine {
    text: String,
    fail: bool,
    panic: bool,
    hints: Mutex<Vec<RequestHints>>,
    calls: AtomicUsize,
    gate: Option<Arc<Gate>>,
}

/// A door the fake engine waits at until the test opens it.
#[derive(Default)]
struct Gate {
    open: Mutex<bool>,
    cv: Condvar,
    arrived: AtomicUsize,
}

impl Gate {
    fn wait(&self) {
        self.arrived.fetch_add(1, Ordering::SeqCst);
        let mut open = self.open.lock().unwrap();
        while !*open {
            open = self.cv.wait(open).unwrap();
        }
    }

    fn open(&self) {
        *self.open.lock().unwrap() = true;
        self.cv.notify_all();
    }
}

impl FakeEngine {
    fn saying(text: &str) -> Self {
        Self {
            text: text.into(),
            ..Default::default()
        }
    }

    fn enter(&self, hints: &RequestHints) -> Result<(), TranscribeError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.hints.lock().unwrap().push(hints.clone());
        if let Some(gate) = &self.gate {
            gate.wait();
        }
        if self.panic {
            panic!("engine exploded");
        }
        if self.fail {
            return Err(TranscribeError::InferenceFailed("decoder fell over".into()));
        }
        Ok(())
    }
}

impl Transcriber for FakeEngine {
    fn transcribe(&self, _samples: &[f32]) -> Result<String, TranscribeError> {
        self.transcribe_with_hints(_samples, &RequestHints::default())
    }

    fn transcribe_with_hints(
        &self,
        _samples: &[f32],
        hints: &RequestHints,
    ) -> Result<String, TranscribeError> {
        self.enter(hints)?;
        Ok(format!(" {} ", self.text))
    }

    fn transcribe_timed_with_hints(
        &self,
        samples: &[f32],
        hints: &RequestHints,
    ) -> Result<Vec<TimedSegment>, TranscribeError> {
        self.enter(hints)?;
        let end = samples.len() as f32 / 16_000.0;
        let mid = end / 2.0;
        let words: Vec<&str> = self.text.split_whitespace().collect();
        let half = words.len() / 2;
        Ok(vec![
            TimedSegment {
                text: format!(" {}", words[..half].join(" ")),
                start_secs: 0.0,
                end_secs: mid,
                words: Vec::new(),
            },
            TimedSegment {
                text: format!(" {}", words[half..].join(" ")),
                start_secs: mid,
                end_secs: end,
                words: Vec::new(),
            },
        ])
    }

    fn last_detected_language(&self) -> Option<String> {
        Some("en".into())
    }
}

/// What the fake daemon answers to a lease.
enum Answer {
    Ready(Arc<FakeEngine>),
    Busy(BusyReason),
    Load(Box<voxtype::Config>),
}

struct FakeBackend {
    answer: Answer,
    panics: AtomicUsize,
}

#[async_trait]
impl Backend for FakeBackend {
    fn model(&self) -> ModelInfo {
        ModelInfo {
            id: "base.en".into(),
            engine: "whisper".into(),
        }
    }

    async fn lease(&self) -> Lease {
        match &self.answer {
            Answer::Ready(engine) => Lease::Ready(engine.clone()),
            Answer::Busy(reason) => Lease::Busy(*reason),
            Answer::Load(config) => Lease::Load(config.clone()),
        }
    }

    fn engine_panicked(&self) {
        self.panics.fetch_add(1, Ordering::SeqCst);
    }
}

fn options() -> ServeOptions {
    ServeOptions {
        max_upload_bytes: 1024 * 1024,
        max_audio_secs: 30,
        max_queued_requests: 4,
        loopback_only: true,
        ffmpeg: Ffmpeg::Disabled,
        api_key: None,
    }
}

struct TestServer {
    addr: SocketAddr,
    backend: Arc<FakeBackend>,
    _handle: ServerHandle,
}

impl TestServer {
    fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.addr, path)
    }
}

async fn start_with(answer: Answer, options: ServeOptions) -> TestServer {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backend = Arc::new(FakeBackend {
        answer,
        panics: AtomicUsize::new(0),
    });
    let handle = serve(listener, options, backend.clone()).unwrap();
    TestServer {
        addr: handle.local_addr(),
        backend,
        _handle: handle,
    }
}

async fn start(engine: FakeEngine) -> (TestServer, Arc<FakeEngine>) {
    let engine = Arc::new(engine);
    let server = start_with(Answer::Ready(engine.clone()), options()).await;
    (server, engine)
}

/// Mono 16-bit WAV of `secs` seconds at `rate`.
fn wav(secs: f32, rate: u32) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::new(&mut cursor, spec).unwrap();
    for i in 0..(secs * rate as f32) as u32 {
        let t = i as f32 / rate as f32;
        writer
            .write_sample(((t * 440.0 * std::f32::consts::TAU).sin() * 8000.0) as i16)
            .unwrap();
    }
    writer.finalize().unwrap();
    cursor.into_inner()
}

fn audio_form(bytes: Vec<u8>) -> Form {
    Form::new()
        .part(
            "file",
            Part::bytes(bytes)
                .file_name("speech.wav")
                .mime_str("audio/wav")
                .unwrap(),
        )
        .text("model", "whisper-1")
}

async fn post(server: &TestServer, form: Form) -> reqwest::Response {
    reqwest::Client::new()
        .post(server.url("/v1/audio/transcriptions"))
        .multipart(form)
        .send()
        .await
        .unwrap()
}

async fn error_of(response: reqwest::Response) -> (StatusCode, Value) {
    let status = response.status();
    let body: Value = response.json().await.unwrap();
    assert!(body["error"]["message"].is_string(), "{body}");
    assert!(body["error"]["type"].is_string(), "{body}");
    (status, body["error"].clone())
}

#[tokio::test]
async fn json_response_is_text_and_usage() {
    let (server, _) = start(FakeEngine::saying("hello from voxtype")).await;
    let response = post(&server, audio_form(wav(2.0, 16_000))).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()["content-type"].to_str().unwrap(),
        "application/json"
    );
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["text"], "hello from voxtype");
    assert_eq!(body["usage"]["type"], "duration");
    assert_eq!(body["usage"]["seconds"], 2);
}

#[tokio::test]
async fn every_response_format() {
    let (server, _) = start(FakeEngine::saying("one two three four")).await;

    let text = post(
        &server,
        audio_form(wav(4.0, 16_000)).text("response_format", "text"),
    )
    .await;
    assert_eq!(text.status(), StatusCode::OK);
    assert!(text.headers()["content-type"]
        .to_str()
        .unwrap()
        .starts_with("text/plain"));
    assert_eq!(text.text().await.unwrap(), "one two three four\n");

    let verbose: Value = post(
        &server,
        audio_form(wav(4.0, 16_000)).text("response_format", "verbose_json"),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(verbose["task"], "transcribe");
    assert_eq!(verbose["language"], "english");
    assert_eq!(verbose["duration"], 4.0);
    assert_eq!(verbose["text"], "one two three four");
    assert_eq!(verbose["segments"].as_array().unwrap().len(), 2);
    assert_eq!(verbose["segments"][1]["start"], 2.0);
    assert_eq!(verbose["segments"][1]["text"], " three four");

    let srt = post(
        &server,
        audio_form(wav(4.0, 16_000)).text("response_format", "srt"),
    )
    .await
    .text()
    .await
    .unwrap();
    assert_eq!(
        srt,
        "1\n00:00:00,000 --> 00:00:02,000\none two\n\n2\n00:00:02,000 --> 00:00:04,000\nthree four\n\n"
    );

    let vtt = post(
        &server,
        audio_form(wav(4.0, 16_000)).text("response_format", "vtt"),
    )
    .await;
    assert_eq!(
        vtt.headers()["content-type"].to_str().unwrap(),
        "text/vtt; charset=utf-8"
    );
    assert_eq!(
        vtt.text().await.unwrap(),
        "WEBVTT\n\n00:00:00.000 --> 00:00:02.000\none two\n\n00:00:02.000 --> 00:00:04.000\nthree four\n\n"
    );
}

#[tokio::test]
async fn language_prompt_and_temperature_reach_the_engine() {
    let (server, engine) = start(FakeEngine::saying("hallo welt")).await;
    let form = audio_form(wav(1.0, 16_000))
        .text("language", "DE")
        .text("prompt", "Voxtype, Hyprland")
        .text("temperature", "0.2")
        // Fields the API does not use are accepted and ignored.
        .text("timestamp_granularities[]", "segment")
        .text("stream", "false");
    let response = post(&server, form).await;
    assert_eq!(response.status(), StatusCode::OK);
    let hints = engine.hints.lock().unwrap()[0].clone();
    assert_eq!(hints.language.as_deref(), Some("de"));
    assert_eq!(hints.prompt.as_deref(), Some("Voxtype, Hyprland"));
    assert_eq!(hints.temperature, Some(0.2));
}

#[tokio::test]
async fn any_model_name_is_served_and_model_may_be_omitted() {
    let (server, engine) = start(FakeEngine::saying("ok")).await;
    let form = Form::new()
        .part("file", Part::bytes(wav(1.0, 16_000)).file_name("a.wav"))
        .text("model", "gpt-4o-transcribe");
    assert_eq!(post(&server, form).await.status(), StatusCode::OK);
    let form = Form::new().part("file", Part::bytes(wav(1.0, 16_000)).file_name("a.wav"));
    assert_eq!(post(&server, form).await.status(), StatusCode::OK);
    assert_eq!(engine.calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn wav_at_other_rates_is_resampled() {
    let (server, _) = start(FakeEngine::saying("one two")).await;
    let verbose: Value = post(
        &server,
        audio_form(wav(3.0, 44_100)).text("response_format", "verbose_json"),
    )
    .await
    .json()
    .await
    .unwrap();
    let duration = verbose["duration"].as_f64().unwrap();
    assert!((duration - 3.0).abs() < 0.05, "{duration}");
}

#[tokio::test]
async fn invalid_requests_get_openai_errors() {
    let (server, engine) = start(FakeEngine::saying("unused")).await;

    let (status, error) =
        error_of(post(&server, Form::new().text("model", "whisper-1")).await).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["param"], "file");
    assert_eq!(error["code"], "missing_required_parameter");
    assert_eq!(error["type"], "invalid_request_error");

    let (status, error) = error_of(
        post(
            &server,
            audio_form(wav(1.0, 16_000)).text("response_format", "xml"),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["param"], "response_format");

    let (status, error) = error_of(
        post(
            &server,
            audio_form(wav(1.0, 16_000)).text("language", "english"),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "invalid_language_format");

    let (status, error) = error_of(
        post(
            &server,
            audio_form(wav(1.0, 16_000)).text("temperature", "2"),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["param"], "temperature");

    let (status, error) =
        error_of(post(&server, audio_form(wav(1.0, 16_000)).text("stream", "true")).await).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["param"], "stream");

    let (status, error) = error_of(post(&server, audio_form(Vec::new())).await).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "empty_file");

    let (status, error) = error_of(post(&server, audio_form(wav(0.05, 16_000))).await).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "audio_too_short");

    let (status, error) = error_of(post(&server, audio_form(wav(31.0, 16_000))).await).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "audio_too_long");

    let (status, error) = error_of(
        post(
            &server,
            audio_form(b"ID3\x04\0\0\0\0\0\0mp3 frames".to_vec()),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "unsupported_file_format");

    let (status, error) = error_of(
        reqwest::Client::new()
            .post(server.url("/v1/audio/transcriptions"))
            .json(&serde_json::json!({ "file": "x", "model": "whisper-1" }))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "invalid_content_type");

    assert_eq!(
        engine.calls.load(Ordering::SeqCst),
        0,
        "nothing reached the engine"
    );
}

#[tokio::test]
async fn uploads_over_the_limit_get_413() {
    let (server, engine) = start(FakeEngine::saying("unused")).await;
    // 40 s of 16 kHz audio is about 1.3 MB, over the 1 MB test limit.
    let (status, error) = error_of(post(&server, audio_form(wav(40.0, 16_000))).await).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(error["code"], "file_too_large");

    // Chunked, with no Content-Length to refuse it up front.
    let body = reqwest::Body::wrap_stream(futures_util::stream::iter(
        (0..40).map(|_| Ok::<_, std::io::Error>(vec![0u8; 64 * 1024])),
    ));
    let form = Form::new().part("file", Part::stream(body).file_name("big.wav"));
    let (status, _) = error_of(post(&server, form).await).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(engine.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn busy_daemon_answers_503_with_retry_after() {
    let server = start_with(Answer::Busy(BusyReason::Dictation), options()).await;
    let response = post(&server, audio_form(wav(1.0, 16_000))).await;
    assert_eq!(response.headers()["retry-after"], "2");
    let (status, error) = error_of(response).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(error["code"], "engine_busy");
    assert_eq!(error["type"], "server_error");

    let server = start_with(Answer::Busy(BusyReason::Meeting), options()).await;
    let response = post(&server, audio_form(wav(1.0, 16_000))).await;
    assert_eq!(response.headers()["retry-after"], "30");
    let (status, error) = error_of(response).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(error["code"], "meeting_in_progress");
}

#[tokio::test]
async fn requests_queue_one_at_a_time_and_overflow_gets_429() {
    let gate = Arc::new(Gate::default());
    let engine = Arc::new(FakeEngine {
        text: "queued".into(),
        gate: Some(gate.clone()),
        ..Default::default()
    });
    let server = Arc::new(
        start_with(
            Answer::Ready(engine.clone()),
            ServeOptions {
                max_queued_requests: 1,
                ..options()
            },
        )
        .await,
    );

    // The first request holds the engine.
    let first = tokio::spawn({
        let server = server.clone();
        async move { post(&server, audio_form(wav(1.0, 16_000))).await.status() }
    });
    wait_for(|| gate.arrived.load(Ordering::SeqCst) == 1).await;

    // The second waits for it; the engine sees only one request so far.
    let second = tokio::spawn({
        let server = server.clone();
        async move { post(&server, audio_form(wav(1.0, 16_000))).await.status() }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(engine.calls.load(Ordering::SeqCst), 1);

    // The queue holds one, so a third is refused.
    let response = post(&server, audio_form(wav(1.0, 16_000))).await;
    assert_eq!(response.headers()["retry-after"], "1");
    let (status, error) = error_of(response).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(error["code"], "rate_limit_exceeded");

    gate.open();
    assert_eq!(first.await.unwrap(), StatusCode::OK);
    assert_eq!(second.await.unwrap(), StatusCode::OK);
    assert_eq!(engine.calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_client_that_hangs_up_keeps_the_engine_until_it_returns() {
    let gate = Arc::new(Gate::default());
    let engine = Arc::new(FakeEngine {
        text: "still running".into(),
        gate: Some(gate.clone()),
        ..Default::default()
    });
    let server = Arc::new(start_with(Answer::Ready(engine.clone()), options()).await);

    let abandoned = tokio::spawn({
        let server = server.clone();
        async move { post(&server, audio_form(wav(1.0, 16_000))).await }
    });
    wait_for(|| gate.arrived.load(Ordering::SeqCst) == 1).await;
    abandoned.abort();
    tokio::time::sleep(Duration::from_millis(200)).await;

    // The next request must wait for the abandoned one's inference.
    let next = tokio::spawn({
        let server = server.clone();
        async move { post(&server, audio_form(wav(1.0, 16_000))).await.status() }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(engine.calls.load(Ordering::SeqCst), 1);
    gate.open();
    assert_eq!(next.await.unwrap(), StatusCode::OK);
    assert_eq!(engine.calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn engine_failures_are_server_errors() {
    let (server, _) = start(FakeEngine {
        fail: true,
        ..FakeEngine::saying("x")
    })
    .await;
    let (status, error) = error_of(post(&server, audio_form(wav(1.0, 16_000))).await).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error["code"], "transcription_failed");

    let (server, _) = start(FakeEngine {
        panic: true,
        ..FakeEngine::saying("x")
    })
    .await;
    let (status, error) = error_of(post(&server, audio_form(wav(1.0, 16_000))).await).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error["code"], "engine_panicked");
    assert_eq!(server.backend.panics.load(Ordering::SeqCst), 1);

    // The server is still up after the panic.
    let models = reqwest::get(server.url("/v1/models")).await.unwrap();
    assert_eq!(models.status(), StatusCode::OK);
}

#[tokio::test]
async fn client_disconnect_during_engine_panic_still_invalidates_backend() {
    let gate = Arc::new(Gate::default());
    let (server, _) = start(FakeEngine {
        panic: true,
        gate: Some(Arc::clone(&gate)),
        ..FakeEngine::saying("x")
    })
    .await;

    // Start a request and drop the client future once the engine is mid-flight.
    let url = server.url("/v1/audio/transcriptions");
    let form = audio_form(wav(1.0, 16_000));
    let client_task = tokio::spawn(async move {
        let _ = reqwest::Client::new()
            .post(url)
            .multipart(form)
            .send()
            .await;
    });
    wait_for(|| gate.arrived.load(Ordering::SeqCst) == 1).await;
    client_task.abort();
    let _ = client_task.await;
    // Give Hyper a moment to observe the closed socket and drop the handler future.
    tokio::time::sleep(Duration::from_millis(50)).await;

    // Release the panicking engine; the detached watcher must still call engine_panicked().
    gate.open();
    wait_for(|| server.backend.panics.load(Ordering::SeqCst) == 1).await;
}

#[tokio::test]
async fn prompt_with_nul_byte_is_rejected() {
    let (server, _) = start(FakeEngine::saying("ok")).await;
    let form = audio_form(wav(1.0, 16_000)).text("prompt", "hello\0world");
    let (status, error) = error_of(post(&server, form).await).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["param"], "prompt");
    assert_eq!(error["code"], "invalid_value");
}

#[tokio::test]
async fn a_model_that_cannot_load_is_503() {
    let mut config = voxtype::Config::default();
    config.whisper.model = "/nonexistent/voxtype-test-model.bin".into();
    let server = start_with(Answer::Load(Box::new(config)), options()).await;
    let (status, error) = error_of(post(&server, audio_form(wav(1.0, 16_000))).await).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(error["code"], "model_unavailable");
}

fn keyed_options() -> ServeOptions {
    ServeOptions {
        api_key: Some(ApiKey::new("vt-local-s3cret", KeySource::Env("TEST_KEY"))),
        ..options()
    }
}

#[tokio::test]
async fn without_a_key_configured_any_or_no_authorization_works() {
    let (server, _) = start(FakeEngine::saying("open")).await;
    let response = reqwest::Client::new()
        .post(server.url("/v1/audio/transcriptions"))
        .bearer_auth("whatever-the-sdk-sends")
        .multipart(audio_form(wav(1.0, 16_000)))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let health: Value = reqwest::get(server.url("/healthz"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["auth"], false);
}

#[tokio::test]
async fn the_correct_key_is_accepted() {
    let engine = Arc::new(FakeEngine::saying("keyed"));
    let server = start_with(Answer::Ready(engine.clone()), keyed_options()).await;
    let client = reqwest::Client::new();
    let response = client
        .post(server.url("/v1/audio/transcriptions"))
        .bearer_auth("vt-local-s3cret")
        .multipart(audio_form(wav(1.0, 16_000)))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["text"], "keyed");
    // The scheme is case-insensitive.
    let models = client
        .get(server.url("/v1/models"))
        .header("Authorization", "bearer vt-local-s3cret")
        .send()
        .await
        .unwrap();
    assert_eq!(models.status(), StatusCode::OK);
}

#[tokio::test]
async fn a_wrong_key_gets_401() {
    let engine = Arc::new(FakeEngine::saying("unused"));
    let server = start_with(Answer::Ready(engine.clone()), keyed_options()).await;
    let client = reqwest::Client::new();
    for wrong in [
        "vt-local-s3cre",
        "vt-local-s3cret-and-more",
        "",
        "VT-LOCAL-S3CRET",
    ] {
        let response = client
            .post(server.url("/v1/audio/transcriptions"))
            .header("Authorization", format!("Bearer {wrong}"))
            .multipart(audio_form(wav(1.0, 16_000)))
            .send()
            .await
            .unwrap();
        assert_eq!(response.headers()["www-authenticate"], "Bearer");
        let (status, error) = error_of(response).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{wrong:?}");
        assert_eq!(error["code"], "invalid_api_key");
        assert_eq!(error["type"], "invalid_request_error");
        assert!(!error["message"].as_str().unwrap().contains("s3cret"));
    }
    let response = client
        .get(server.url("/v1/models"))
        .basic_auth("user", Some("vt-local-s3cret"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(engine.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_missing_header_gets_401_everywhere_but_healthz() {
    let engine = Arc::new(FakeEngine::saying("unused"));
    let server = start_with(Answer::Ready(engine.clone()), keyed_options()).await;
    let (status, error) = error_of(post(&server, audio_form(wav(1.0, 16_000))).await).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(error["code"], "invalid_api_key");
    for path in ["/v1/models", "/v1/models/whisper-1", "/v1/unknown"] {
        let response = reqwest::get(server.url(path)).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
    }
    let health = reqwest::get(server.url("/healthz")).await.unwrap();
    assert_eq!(health.status(), StatusCode::OK);
    let health: Value = health.json().await.unwrap();
    assert_eq!(health["auth"], true);
    assert_eq!(engine.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn models_and_health() {
    let (server, _) = start(FakeEngine::saying("x")).await;

    let health: Value = reqwest::get(server.url("/healthz"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["status"], "ok");
    assert_eq!(health["auth"], false);

    let list: Value = reqwest::get(server.url("/v1/models"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list["object"], "list");
    let ids: Vec<&str> = list["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["base.en", "whisper-1"]);
    assert_eq!(list["data"][0]["object"], "model");
    assert_eq!(list["data"][0]["owned_by"], "voxtype");

    let one: Value = reqwest::get(server.url("/v1/models/whisper-1"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(one["id"], "whisper-1");

    let (status, error) =
        error_of(reqwest::get(server.url("/v1/models/gpt-5")).await.unwrap()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "model_not_found");
}

#[tokio::test]
async fn unknown_routes_and_methods() {
    let (server, _) = start(FakeEngine::saying("x")).await;
    let (status, error) = error_of(
        reqwest::get(server.url("/v1/chat/completions"))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "unknown_url");

    let (status, error) = error_of(
        reqwest::get(server.url("/v1/audio/transcriptions"))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(error["code"], "method_not_allowed");
}

#[tokio::test]
async fn web_pages_are_refused() {
    let (server, engine) = start(FakeEngine::saying("x")).await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/v1/audio/transcriptions"))
        .header("Origin", "https://example.com")
        .multipart(audio_form(wav(1.0, 16_000)))
        .send()
        .await
        .unwrap();
    let (status, error) = error_of(response).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(error["code"], "forbidden");

    // DNS rebinding: a page's own host name pointed at 127.0.0.1.
    let response = client
        .get(server.url("/v1/models"))
        .header("Host", format!("rebind.example:{}", server.addr.port()))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    let response = client
        .get(format!("http://localhost:{}/v1/models", server.addr.port()))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(engine.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn host_check_is_off_when_serving_the_network() {
    let engine = Arc::new(FakeEngine::saying("x"));
    let server = start_with(
        Answer::Ready(engine),
        ServeOptions {
            loopback_only: false,
            ..options()
        },
    )
    .await;
    let response = reqwest::Client::new()
        .get(server.url("/v1/models"))
        .header("Host", "voxtype.lan:8573")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn other_formats_decode_through_ffmpeg() {
    let Ok(ffmpeg) = which::which("ffmpeg") else {
        eprintln!("ffmpeg not installed, skipping");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("in.wav");
    std::fs::write(&src, wav(2.0, 16_000)).unwrap();
    let ogg = dir.path().join("speech.ogg");
    let encoded = std::process::Command::new(&ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
        .arg(&src)
        .args(["-c:a", "libvorbis"])
        .arg(&ogg)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !encoded {
        eprintln!("ffmpeg cannot encode vorbis here, skipping");
        return;
    }
    let engine = Arc::new(FakeEngine::saying("from ogg"));
    let server = start_with(
        Answer::Ready(engine),
        ServeOptions {
            ffmpeg: Ffmpeg::At(ffmpeg),
            ..options()
        },
    )
    .await;
    let form = Form::new()
        .part(
            "file",
            Part::bytes(std::fs::read(&ogg).unwrap()).file_name("speech.ogg"),
        )
        .text("model", "whisper-1")
        .text("response_format", "verbose_json");
    let response = post(&server, form).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["text"], "from ogg");
    let duration = body["duration"].as_f64().unwrap();
    assert!((duration - 2.0).abs() < 0.1, "{duration}");
}

/// The official OpenAI Python SDK against the server, unmodified apart from
/// its base URL. Needs `uv` and network access to fetch the SDK, so it is
/// ignored by default: `cargo test --test stt_api -- --ignored`.
#[tokio::test]
#[ignore]
async fn openai_python_sdk_works_unmodified() {
    let uv = which::which("uv").expect("uv is required for this test");
    let (server, _) = start(FakeEngine::saying("the quick brown fox")).await;
    let keyed = start_with(
        Answer::Ready(Arc::new(FakeEngine::saying("with a key"))),
        keyed_options(),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let audio = dir.path().join("speech.wav");
    std::fs::write(&audio, wav(2.0, 16_000)).unwrap();
    let script = r#"
import sys
from openai import OpenAI, APIStatusError, AuthenticationError
client = OpenAI(base_url=sys.argv[1], api_key="unused")
with open(sys.argv[2], "rb") as f:
    t = client.audio.transcriptions.create(model="whisper-1", file=f)
assert t.text == "the quick brown fox", t
with open(sys.argv[2], "rb") as f:
    v = client.audio.transcriptions.create(
        model="whisper-1", file=f, response_format="verbose_json", language="en")
assert v.language == "english" and len(v.segments) == 2, v
with open(sys.argv[2], "rb") as f:
    s = client.audio.transcriptions.create(model="whisper-1", file=f, response_format="srt")
assert s.startswith("1\n00:00:00,000 --> "), s
with open(sys.argv[2], "rb") as f:
    x = client.audio.transcriptions.create(model="whisper-1", file=f, response_format="text")
assert x.strip() == "the quick brown fox", x
assert [m.id for m in client.models.list()] == ["base.en", "whisper-1"]
try:
    with open(sys.argv[2], "rb") as f:
        client.audio.transcriptions.create(model="whisper-1", file=f, language="english")
    raise SystemExit("expected a 400")
except APIStatusError as e:
    assert e.status_code == 400 and e.body["code"] == "invalid_language_format", e.body
keyed = OpenAI(base_url=sys.argv[3], api_key="vt-local-s3cret")
with open(sys.argv[2], "rb") as f:
    k = keyed.audio.transcriptions.create(model="whisper-1", file=f)
assert k.text == "with a key", k
try:
    OpenAI(base_url=sys.argv[3], api_key="wrong", max_retries=0).models.list()
    raise SystemExit("expected a 401")
except AuthenticationError as e:
    assert e.status_code == 401 and e.body["code"] == "invalid_api_key", e.body
print("sdk ok")
"#;
    let script_path = dir.path().join("sdk.py");
    std::fs::write(&script_path, script).unwrap();
    let output = tokio::process::Command::new(uv)
        .args([
            "run",
            "--quiet",
            "--no-project",
            "--with",
            "openai",
            "python",
        ])
        .arg(&script_path)
        .arg(server.url("/v1"))
        .arg(&audio)
        .arg(keyed.url("/v1"))
        .output()
        .await
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "stdout: {stdout}\nstderr: {stderr}"
    );
    assert!(stdout.contains("sdk ok"), "{stdout}");
}

/// A real Whisper model through the API, with a language hint. Ignored by
/// default because it needs a downloaded model:
/// `VOXTYPE_API_TEST_MODEL=~/.local/share/voxtype/models/ggml-tiny.bin \
///  cargo test --test stt_api -- --ignored real_whisper`
#[tokio::test]
#[ignore]
async fn real_whisper_model_transcribes_speech() {
    let model = std::env::var("VOXTYPE_API_TEST_MODEL").unwrap_or_else(|_| {
        dirs::data_dir()
            .unwrap()
            .join("voxtype/models/ggml-tiny.bin")
            .to_string_lossy()
            .into_owned()
    });
    assert!(
        std::path::Path::new(&model).exists(),
        "set VOXTYPE_API_TEST_MODEL to a Whisper model"
    );
    let mut config = voxtype::Config::default();
    config.whisper.model = model;
    let server = start_with(Answer::Load(Box::new(config)), options()).await;
    let speech = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/vad/speech_hello.wav"
    ))
    .unwrap();
    let form = audio_form(speech)
        .text("language", "en")
        .text("response_format", "verbose_json");
    let response = post(&server, form).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await.unwrap();
    let text = body["text"].as_str().unwrap().to_lowercase();
    assert!(text.contains("hello"), "{body}");
    assert_eq!(body["language"], "english");
    assert!(!body["segments"].as_array().unwrap().is_empty(), "{body}");
}

/// The daemon serves on a socket systemd passes it. Run under
/// systemd-socket-activate, which execs the test on the first connection:
/// `systemd-socket-activate -l 127.0.0.1:58573 <stt_api test binary> \
///  --ignored --exact socket_activation_is_adopted &` then
/// `curl http://127.0.0.1:58573/healthz`.
#[tokio::test]
#[ignore]
async fn socket_activation_is_adopted() {
    if std::env::var_os("LISTEN_FDS").is_none() {
        eprintln!("not started by socket activation, skipping");
        return;
    }
    // A port that cannot be bound, to prove the passed socket was used.
    let api = voxtype::config::ApiConfig {
        enabled: true,
        port: 1,
        ..Default::default()
    };
    let (listener, adopted) = voxtype::stt_api::adopt_or_bind(&api).unwrap();
    assert!(adopted);
    let backend = Arc::new(FakeBackend {
        answer: Answer::Busy(BusyReason::Dictation),
        panics: AtomicUsize::new(0),
    });
    let handle = serve(listener, options(), backend).unwrap();
    eprintln!("serving on {}", handle.local_addr());
    tokio::time::sleep(Duration::from_secs(3)).await;
}

async fn wait_for(mut condition: impl FnMut() -> bool) {
    for _ in 0..200 {
        if condition() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("condition not met within 2 s");
}
