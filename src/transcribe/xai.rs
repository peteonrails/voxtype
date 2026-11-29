//! xAI Grok Speech-to-Text (`POST https://api.x.ai/v1/stt`).
//!
//! A batch engine: the finished recording is sent in one multipart request
//! when recording stops, and the transcript comes back as `{"text": ...}`.
//! The request is not OpenAI-compatible, so it does not share the remote
//! Whisper path.

use super::Transcriber;
use crate::config::XaiConfig;
use crate::error::TranscribeError;
use std::io::Cursor;
use std::net::IpAddr;
use std::time::Duration;

/// Longest error detail from the server that reaches a message or the log.
const DETAIL_LIMIT: usize = 300;

pub struct XaiTranscriber {
    endpoint: String,
    language: Option<String>,
    format: bool,
    timeout: Duration,
    api_key: String,
}

/// Written out so the key never reaches a log line or a test failure.
impl std::fmt::Debug for XaiTranscriber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            endpoint,
            language,
            format,
            timeout,
            api_key: _,
        } = self;
        f.debug_struct("XaiTranscriber")
            .field("endpoint", endpoint)
            .field("language", language)
            .field("format", format)
            .field("timeout", timeout)
            .field("api_key", &"<redacted>")
            .finish()
    }
}

/// Check an `[xai]` config the way the engine does at startup: the endpoint
/// and the API key. Logs nothing, so `voxtype doctor` can call it too.
pub fn check_config(config: &XaiConfig) -> Result<(), TranscribeError> {
    checked_endpoint(config.endpoint())?;
    config
        .resolve_api_key()
        .map(|_| ())
        .map_err(|e| TranscribeError::ConfigError(e.to_string()))
}

/// The endpoint, refused unless it is HTTPS or plain HTTP on a loopback
/// address (local testing). The key travels in a header, so it must never
/// cross a network in the clear.
fn checked_endpoint(endpoint: &str) -> Result<String, TranscribeError> {
    let url = reqwest::Url::parse(endpoint).map_err(|e| {
        TranscribeError::ConfigError(format!("Invalid [xai] endpoint '{endpoint}': {e}"))
    })?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(TranscribeError::ConfigError(
            "[xai] endpoint must not contain credentials".into(),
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
            return Err(TranscribeError::ConfigError(format!(
                "[xai] endpoint must use HTTPS (plain HTTP only on localhost), got: {endpoint}"
            )))
        }
    }
    Ok(endpoint.trim_end_matches('/').to_string())
}

impl XaiTranscriber {
    pub fn new(config: &XaiConfig) -> Result<Self, TranscribeError> {
        let endpoint = checked_endpoint(config.endpoint())?;
        let api_key = config
            .resolve_api_key()
            .map_err(|e| TranscribeError::ConfigError(e.to_string()))?;
        let language = config.language_code().map(str::to_string);

        tracing::info!(
            "Configured xAI STT: endpoint={endpoint}, language={}, key from {}",
            language.as_deref().unwrap_or("auto"),
            api_key.source,
        );

        Ok(Self {
            endpoint,
            language,
            format: config.format,
            timeout: Duration::from_secs(config.timeout_secs.unwrap_or(120).max(5)),
            api_key: api_key.expose().to_string(),
        })
    }

    fn encode_wav(samples: &[f32]) -> Result<Vec<u8>, TranscribeError> {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 16000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut buffer = Cursor::new(Vec::new());
        let mut writer = hound::WavWriter::new(&mut buffer, spec).map_err(|e| {
            TranscribeError::AudioFormat(format!("Failed to create WAV writer: {e}"))
        })?;
        for &sample in samples {
            let scaled = (sample.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
            writer.write_sample(scaled).map_err(|e| {
                TranscribeError::AudioFormat(format!("Failed to write sample: {e}"))
            })?;
        }
        writer
            .finalize()
            .map_err(|e| TranscribeError::AudioFormat(format!("Failed to finalize WAV: {e}")))?;
        Ok(buffer.into_inner())
    }

    /// The multipart body. xAI requires the `file` part last, and refuses
    /// `format=true` without a language, so `format` goes only with one.
    fn build_multipart(&self, wav: &[u8]) -> (String, Vec<u8>) {
        let boundary = format!(
            "----VoxtypeXai{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let mut body = Vec::new();
        if let Some(ref lang) = self.language {
            push_text_field(&mut body, &boundary, "language", lang);
            if self.format {
                push_text_field(&mut body, &boundary, "format", "true");
            }
        }
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            b"Content-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\n",
        );
        body.extend_from_slice(b"Content-Type: audio/wav\r\n\r\n");
        body.extend_from_slice(wav);
        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        (boundary, body)
    }

    fn post(&self, boundary: &str, body: &[u8]) -> Result<ureq::Response, Box<ureq::Error>> {
        ureq::post(&self.endpoint)
            .timeout(self.timeout)
            .set(
                "Content-Type",
                &format!("multipart/form-data; boundary={boundary}"),
            )
            .set("Authorization", &format!("Bearer {}", self.api_key))
            .set("User-Agent", "voxtype")
            .send_bytes(body)
            .map_err(Box::new)
    }
}

fn push_text_field(body: &mut Vec<u8>, boundary: &str, name: &str, value: &str) {
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
    );
    body.extend_from_slice(value.as_bytes());
    body.extend_from_slice(b"\r\n");
}

/// A status code as a message that says what to do about it. The server's
/// own detail is appended, shortened; it never contains the key, which
/// travels only in the request header.
fn status_message(code: u16, detail: &str) -> String {
    let what = match code {
        400 => "xAI refused the request (check [xai] language)",
        401 => "xAI rejected the API key",
        403 => "the xAI API key has no access to speech-to-text",
        413 => "the recording is too large for xAI",
        429 => "xAI rate limit or spending limit reached",
        500..=599 => "xAI had a server error",
        _ => "xAI returned an error",
    };
    let detail = truncate(detail.trim());
    if detail.is_empty() {
        format!("{what} (HTTP {code})")
    } else {
        format!("{what} (HTTP {code}): {detail}")
    }
}

fn truncate(detail: &str) -> String {
    match detail.char_indices().nth(DETAIL_LIMIT) {
        Some((cut, _)) => format!("{}...", &detail[..cut]),
        None => detail.to_string(),
    }
}

fn map_request_error(error: Box<ureq::Error>) -> TranscribeError {
    match *error {
        ureq::Error::Status(code, response) => {
            let detail = response.into_string().unwrap_or_default();
            let message = status_message(code, &detail);
            match code {
                401 | 403 | 400 => TranscribeError::ConfigError(message),
                _ => TranscribeError::RemoteError(message),
            }
        }
        ureq::Error::Transport(transport) => {
            TranscribeError::NetworkError(format!("xAI STT request failed: {transport}"))
        }
    }
}

fn parse_response(body: &str) -> Result<String, TranscribeError> {
    let json: serde_json::Value = serde_json::from_str(body).map_err(|e| {
        TranscribeError::RemoteError(format!("Failed to parse xAI STT response: {e}"))
    })?;
    json.get("text")
        .and_then(|v| v.as_str())
        .map(|text| text.trim().to_string())
        .ok_or_else(|| {
            TranscribeError::RemoteError(format!(
                "xAI STT response has no 'text': {}",
                truncate(body)
            ))
        })
}

impl Transcriber for XaiTranscriber {
    fn transcribe(&self, samples: &[f32]) -> Result<String, TranscribeError> {
        if samples.is_empty() {
            return Err(TranscribeError::AudioFormat("Empty audio buffer".into()));
        }
        let start = std::time::Instant::now();
        let wav = Self::encode_wav(samples)?;
        let (boundary, body) = self.build_multipart(&wav);
        let response = self.post(&boundary, &body).map_err(map_request_error)?;
        let body = response.into_string().map_err(|e| {
            TranscribeError::NetworkError(format!("Failed to read xAI STT response: {e}"))
        })?;
        let text = parse_response(&body)?;
        tracing::info!(
            "xAI transcription completed in {:.2}s ({} chars)",
            start.elapsed().as_secs_f32(),
            text.chars().count()
        );
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Mutex;

    /// Serializes the tests that read or change the key variables.
    fn env_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: Mutex<()> = Mutex::new(());
        LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn clear_key_env() {
        for var in crate::config::XAI_API_KEY_ENV_VARS {
            std::env::remove_var(var);
        }
    }

    thread_local! {
        /// Key files for this test's thread, removed when the thread ends.
        static KEY_DIR: tempfile::TempDir = tempfile::tempdir().unwrap();
    }

    fn key_file(key: &str) -> String {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        KEY_DIR.with(|dir| {
            let path = dir
                .path()
                .join(format!("key-{}", NEXT.fetch_add(1, Ordering::Relaxed)));
            std::fs::write(&path, key).unwrap();
            path.display().to_string()
        })
    }

    /// A transcriber for `endpoint` whose key comes from a key file, whatever
    /// the environment of other tests holds.
    fn transcriber(endpoint: &str, language: Option<&str>) -> XaiTranscriber {
        let _guard = env_lock();
        clear_key_env();
        XaiTranscriber::new(&XaiConfig {
            api_key_file: Some(key_file("xai-test-key\n")),
            endpoint: Some(endpoint.into()),
            language: language.map(str::to_string),
            ..Default::default()
        })
        .unwrap()
    }

    /// A one-request HTTP server on loopback that answers `status` with
    /// `body` and hands back the raw request it received.
    fn spawn_server(status: &str, body: &str) -> (String, std::thread::JoinHandle<Vec<u8>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let status = status.to_string();
        let body = body.to_string();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut chunk = [0u8; 8192];
            let header_end = loop {
                let read = stream.read(&mut chunk).unwrap();
                request.extend_from_slice(&chunk[..read]);
                if let Some(pos) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos + 4;
                }
                assert!(read > 0, "connection closed before headers ended");
            };
            let headers = String::from_utf8_lossy(&request[..header_end]).to_lowercase();
            let length = headers
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            while request.len() - header_end < length {
                let read = stream.read(&mut chunk).unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&chunk[..read]);
            }
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
            request
        });
        (format!("http://{address}/v1/stt"), handle)
    }

    #[test]
    fn wav_has_riff_header() {
        let wav = XaiTranscriber::encode_wav(&[0.1_f32; 160]).unwrap();
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
    }

    #[test]
    fn autodetect_omits_language_and_format() {
        let t = transcriber("https://api.x.ai/v1/stt", None);
        let (_b, body) = t.build_multipart(b"WAV");
        let s = String::from_utf8_lossy(&body);
        assert!(!s.contains("name=\"format\""));
        assert!(!s.contains("name=\"language\""));
        assert!(s.contains("name=\"file\""));
    }

    #[test]
    fn language_and_format_come_before_the_file() {
        let t = transcriber("https://api.x.ai/v1/stt", Some("en"));
        let (_b, body) = t.build_multipart(b"WAV");
        let s = String::from_utf8_lossy(&body);
        let lang = s.find("name=\"language\"").unwrap();
        let format = s.find("name=\"format\"").unwrap();
        let file = s.find("name=\"file\"").unwrap();
        assert!(lang < format && format < file, "{s}");
    }

    #[test]
    fn plain_http_is_refused_except_on_loopback() {
        for endpoint in [
            "http://api.x.ai/v1/stt",
            "http://192.168.1.5/stt",
            "ftp://x/",
        ] {
            assert!(checked_endpoint(endpoint).is_err(), "{endpoint}");
        }
        for endpoint in [
            "https://api.x.ai/v1/stt",
            "http://127.0.0.1:9/v1/stt",
            "http://localhost/v1/stt",
            "http://[::1]/v1/stt",
        ] {
            assert!(checked_endpoint(endpoint).is_ok(), "{endpoint}");
        }
    }

    #[test]
    fn environment_key_wins_over_the_key_file() {
        let _guard = env_lock();
        clear_key_env();
        let config = XaiConfig {
            api_key_file: Some(key_file("file-key")),
            ..Default::default()
        };
        assert_eq!(XaiTranscriber::new(&config).unwrap().api_key, "file-key");
        std::env::set_var("XAI_API_KEY", "provider-key");
        assert_eq!(
            XaiTranscriber::new(&config).unwrap().api_key,
            "provider-key"
        );
        std::env::set_var("VOXTYPE_XAI_API_KEY", "voxtype-key");
        let key = XaiTranscriber::new(&config).unwrap().api_key;
        clear_key_env();
        assert_eq!(key, "voxtype-key");
    }

    /// With no key anywhere, the error names every way to set one. The
    /// environment is supplied, so a key on the machine running the tests
    /// cannot answer.
    #[test]
    fn missing_key_names_every_way_to_set_one() {
        let scratch = tempfile::tempdir().unwrap();
        let home = scratch.path().display().to_string();
        let error = crate::config::XAI_KEY
            .resolve_with(None, |var| (var == "HOME").then(|| home.clone()))
            .unwrap_err();
        let message = error.to_string();
        assert!(message.contains("XAI_API_KEY"), "{message}");
        assert!(message.contains("[xai] api_key_file"), "{message}");
        assert!(message.contains("voxtype/keys/xai"), "{message}");
    }

    #[test]
    fn check_config_refuses_an_insecure_endpoint_before_the_key() {
        let config = XaiConfig {
            endpoint: Some("http://example.com/v1/stt".into()),
            ..Default::default()
        };
        let message = check_config(&config).unwrap_err().to_string();
        assert!(message.contains("HTTPS"), "{message}");
    }

    #[test]
    fn debug_output_never_contains_the_key() {
        let t = transcriber("https://api.x.ai/v1/stt", None);
        let debug = format!("{t:?}");
        assert!(!debug.contains("xai-test-key"), "{debug}");
        assert!(debug.contains("<redacted>"), "{debug}");
    }

    #[test]
    fn posts_multipart_audio_with_a_bearer_key_and_returns_the_text() {
        let (url, server) = spawn_server("200 OK", r#"{"text":"  hello from grok  "}"#);
        let t = transcriber(&url, Some("ru"));
        let text = t.transcribe(&[0.25_f32; 1600]).unwrap();
        assert_eq!(text, "hello from grok");

        let request = server.join().unwrap();
        let header_end = request.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let headers = String::from_utf8_lossy(&request[..header_end]).to_lowercase();
        assert!(headers.starts_with("post /v1/stt "), "{headers}");
        assert!(
            headers.contains("authorization: bearer xai-test-key\r\n"),
            "{headers}"
        );
        assert!(headers.contains("content-type: multipart/form-data; boundary="));
        let body = String::from_utf8_lossy(&request[header_end..]);
        assert!(body.contains("name=\"language\"\r\n\r\nru\r\n"), "{body}");
        assert!(body.contains("name=\"format\"\r\n\r\ntrue\r\n"), "{body}");
        assert!(
            body.contains("Content-Type: audio/wav\r\n\r\nRIFF"),
            "{body}"
        );
        assert!(!body.contains("xai-test-key"));
    }

    #[test]
    fn an_empty_transcript_is_not_an_error() {
        let (url, server) = spawn_server("200 OK", r#"{"text":""}"#);
        let t = transcriber(&url, None);
        assert_eq!(t.transcribe(&[0.0_f32; 160]).unwrap(), "");
        server.join().unwrap();
    }

    #[test]
    fn a_response_without_text_is_an_error() {
        let (url, server) = spawn_server("200 OK", r#"{"words":[]}"#);
        let t = transcriber(&url, None);
        let error = t.transcribe(&[0.1_f32; 160]).unwrap_err();
        assert!(matches!(error, TranscribeError::RemoteError(_)), "{error}");
        server.join().unwrap();
    }

    #[test]
    fn http_errors_say_what_to_fix() {
        for (status, expect, config_error) in [
            ("401 Unauthorized", "rejected the API key", true),
            ("403 Forbidden", "no access", true),
            ("429 Too Many Requests", "rate limit", false),
            ("503 Service Unavailable", "server error", false),
        ] {
            let (url, server) = spawn_server(status, r#"{"error":"nope"}"#);
            let t = transcriber(&url, None);
            let error = t.transcribe(&[0.1_f32; 160]).unwrap_err();
            let message = error.to_string();
            assert!(message.contains(expect), "{status}: {message}");
            assert!(message.contains("nope"), "{status}: {message}");
            assert!(!message.contains("xai-test-key"), "{status}: {message}");
            assert_eq!(
                matches!(error, TranscribeError::ConfigError(_)),
                config_error,
                "{status}"
            );
            server.join().unwrap();
        }
    }

    #[test]
    fn an_unreachable_server_is_a_network_error() {
        // Bind and drop a listener so the port is closed.
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let t = transcriber(&format!("http://127.0.0.1:{port}/v1/stt"), None);
        let error = t.transcribe(&[0.1_f32; 160]).unwrap_err();
        assert!(matches!(error, TranscribeError::NetworkError(_)), "{error}");
    }

    #[test]
    fn long_server_details_are_shortened() {
        let message = status_message(500, &"x".repeat(1000));
        assert!(message.len() < 400, "{}", message.len());
        assert!(message.ends_with("..."));
    }
}
