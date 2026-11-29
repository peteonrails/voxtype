//! AssemblyAI Dictation API (`POST https://dictation.assemblyai.com/v1/transcribe`).
//!
//! A batch engine: the finished recording goes in one multipart request
//! when recording stops. `/v1/transcribe` takes a recording held in full
//! (up to 20 minutes, any order of parts); `/v1/transcribe/live` is for
//! audio uploaded while it is still being recorded (up to 120 s, WAV or PCM,
//! config first), which voxtype does not do. The answer carries `text`, the
//! words as spoken, and `llm_response`, the same words with filler words
//! and self-corrections removed and punctuation fixed. Voxtype types
//! `llm_response` unless `[assemblyai] cleanup = false`, and falls back to
//! `text` when the rewrite failed (`llm_response` is null) or came back
//! empty.
//!
//! The `config` part carries only fields the API documents: AssemblyAI
//! refuses an unknown field with HTTP 400.

use super::Transcriber;
use crate::config::AssemblyAiConfig;
use crate::error::TranscribeError;
use std::io::Cursor;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::Duration;

/// Longest error detail from the server that reaches a message or the log.
const DETAIL_LIMIT: usize = 300;

/// Keyterms sent with one request: the Dictation API takes up to 100
/// terms, 8000 characters in all.
const KEYTERM_LIMIT: usize = 100;
const KEYTERM_CHAR_LIMIT: usize = 8000;

pub struct AssemblyAiTranscriber {
    endpoint: String,
    cleanup: bool,
    language_codes: Vec<String>,
    stt_prompt: Option<String>,
    llm_instruction: Option<String>,
    rewrite_mode: Option<String>,
    timeout: Duration,
    api_key: String,
    /// Vocabulary for the next request, set per recording by the daemon.
    active_vocabulary: Mutex<Vec<String>>,
}

/// Written out so the key never reaches a log line or a test failure.
impl std::fmt::Debug for AssemblyAiTranscriber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            endpoint,
            cleanup,
            language_codes,
            stt_prompt,
            llm_instruction,
            rewrite_mode,
            timeout,
            api_key: _,
            active_vocabulary,
        } = self;
        f.debug_struct("AssemblyAiTranscriber")
            .field("endpoint", endpoint)
            .field("cleanup", cleanup)
            .field("language_codes", language_codes)
            .field("stt_prompt", stt_prompt)
            .field("llm_instruction", llm_instruction)
            .field("rewrite_mode", rewrite_mode)
            .field("timeout", timeout)
            .field("api_key", &"<redacted>")
            .field("active_vocabulary", active_vocabulary)
            .finish()
    }
}

/// Check an `[assemblyai]` config the way the engine does at startup: the
/// endpoint, the settings AssemblyAI would refuse, and the API key. Logs
/// nothing, so `voxtype doctor` can call it.
pub fn check_config(config: &AssemblyAiConfig) -> Result<(), TranscribeError> {
    checked_endpoint(&config.endpoint)?;
    config
        .check_settings()
        .map_err(TranscribeError::ConfigError)?;
    config
        .resolve_api_key()
        .map(|_| ())
        .map_err(|e| TranscribeError::ConfigError(e.to_string()))
}

/// The endpoint, refused unless it is HTTPS or plain HTTP on a loopback
/// address (local testing). The key travels in a header, so it must never
/// cross a network in the clear.
fn checked_endpoint(endpoint: &str) -> Result<String, TranscribeError> {
    let endpoint = endpoint.trim();
    let url = reqwest::Url::parse(endpoint).map_err(|e| {
        TranscribeError::ConfigError(format!("Invalid [assemblyai] endpoint '{endpoint}': {e}"))
    })?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(TranscribeError::ConfigError(
            "[assemblyai] endpoint must not contain credentials".into(),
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
                "[assemblyai] endpoint must use HTTPS (plain HTTP only on localhost), \
                 got: {endpoint}"
            )))
        }
    }
    Ok(endpoint.to_string())
}

impl AssemblyAiTranscriber {
    pub fn new(config: &AssemblyAiConfig) -> Result<Self, TranscribeError> {
        let endpoint = checked_endpoint(&config.endpoint)?;
        config
            .check_settings()
            .map_err(TranscribeError::ConfigError)?;
        let api_key = config
            .resolve_api_key()
            .map_err(|e| TranscribeError::ConfigError(e.to_string()))?;
        let language_codes: Vec<String> =
            config.languages().into_iter().map(str::to_string).collect();

        tracing::info!(
            "Configured AssemblyAI Dictation: endpoint={endpoint}, cleanup={}, languages={}, \
             key from {}",
            config.cleanup,
            if language_codes.is_empty() {
                "auto".to_string()
            } else {
                language_codes.join(",")
            },
            api_key.source,
        );

        Ok(Self {
            endpoint,
            cleanup: config.cleanup,
            language_codes,
            stt_prompt: config.stt_prompt().map(str::to_string),
            llm_instruction: config.llm_instruction().map(str::to_string),
            rewrite_mode: config.rewrite_mode().map(str::to_string),
            timeout: Duration::from_secs(config.timeout_secs.max(5)),
            api_key: api_key.expose().to_string(),
            active_vocabulary: Mutex::new(Vec::new()),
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

    /// Profile vocabulary as keyterms, blanks dropped and cut to the API's
    /// limits (100 terms, 8000 characters in all) with a warning.
    fn keyterms(&self) -> Vec<String> {
        let vocabulary = self
            .active_vocabulary
            .lock()
            .map(|terms| terms.clone())
            .unwrap_or_default();
        let wanted = vocabulary.iter().filter(|t| !t.trim().is_empty()).count();
        let mut terms = Vec::new();
        let mut chars = 0;
        for term in vocabulary
            .iter()
            .map(|t| t.trim())
            .filter(|t| !t.is_empty())
        {
            let length = term.chars().count();
            if terms.len() == KEYTERM_LIMIT || chars + length > KEYTERM_CHAR_LIMIT {
                break;
            }
            chars += length;
            terms.push(term.to_string());
        }
        if terms.len() < wanted {
            tracing::warn!(
                "AssemblyAI takes {KEYTERM_LIMIT} keyterms of {KEYTERM_CHAR_LIMIT} characters in \
                 all: sending the first {} of {wanted} vocabulary terms",
                terms.len()
            );
        }
        terms
    }

    /// The optional `config` part: keyterms from the profile vocabulary,
    /// the expected languages, and the prompt and rewrite settings. `None`
    /// when there is nothing to say. Only documented fields go in it.
    fn request_config(&self) -> Option<serde_json::Value> {
        let terms = self.keyterms();
        let mut config = serde_json::Map::new();
        if !terms.is_empty() {
            config.insert("keyterms_prompt".into(), serde_json::json!(terms));
        }
        if !self.language_codes.is_empty() {
            config.insert(
                "language_codes".into(),
                serde_json::json!(self.language_codes),
            );
        }
        for (field, value) in [
            ("stt_prompt", &self.stt_prompt),
            ("llm_instruction", &self.llm_instruction),
            ("rewrite_mode", &self.rewrite_mode),
        ] {
            if let Some(value) = value {
                config.insert(field.into(), serde_json::json!(value));
            }
        }
        (!config.is_empty()).then_some(serde_json::Value::Object(config))
    }

    fn build_multipart(&self, wav: &[u8]) -> (String, Vec<u8>) {
        let boundary = format!(
            "----VoxtypeAssemblyAi{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let mut body = Vec::new();
        if let Some(config) = self.request_config() {
            body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
            body.extend_from_slice(b"Content-Disposition: form-data; name=\"config\"\r\n");
            body.extend_from_slice(b"Content-Type: application/json\r\n\r\n");
            body.extend_from_slice(config.to_string().as_bytes());
            body.extend_from_slice(b"\r\n");
        }
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            b"Content-Disposition: form-data; name=\"audio\"; filename=\"audio.wav\"\r\n",
        );
        body.extend_from_slice(b"Content-Type: audio/wav\r\n\r\n");
        body.extend_from_slice(wav);
        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        (boundary, body)
    }

    fn post(&self, boundary: &str, body: &[u8]) -> Result<ureq::Response, Box<ureq::Error>> {
        // AssemblyAI takes the bare key in `Authorization`, without a scheme.
        ureq::post(&self.endpoint)
            .timeout(self.timeout)
            .set(
                "Content-Type",
                &format!("multipart/form-data; boundary={boundary}"),
            )
            .set("Authorization", &self.api_key)
            .set("User-Agent", "voxtype")
            .send_bytes(body)
            .map_err(Box::new)
    }

    /// The transcript to type: `llm_response` when cleaning up and it is
    /// there, otherwise `text`. A failed rewrite still answers 200, with a
    /// null `llm_response` and the reason in `llm_error`.
    fn pick_transcript(&self, body: &str) -> Result<String, TranscribeError> {
        let json: serde_json::Value = serde_json::from_str(body).map_err(|e| {
            TranscribeError::RemoteError(format!("Failed to parse AssemblyAI response: {e}"))
        })?;
        let field = |name: &str| {
            json.get(name)
                .and_then(|v| v.as_str())
                .map(|text| text.trim().to_string())
        };
        if self.cleanup {
            if let Some(cleaned) = field("llm_response").filter(|t| !t.is_empty()) {
                return Ok(cleaned);
            }
            if let Some(reason) = field("llm_error").filter(|r| !r.is_empty()) {
                tracing::warn!(
                    "AssemblyAI could not clean up this dictation ({reason}); typing the words \
                     as spoken"
                );
            }
        }
        field("text").ok_or_else(|| {
            TranscribeError::RemoteError(format!(
                "AssemblyAI response has no 'text': {}",
                truncate(body)
            ))
        })
    }
}

/// A status code as a message that says what to do about it. The server's
/// own detail is appended, shortened; it never contains the key, which
/// travels only in the request header.
fn status_message(code: u16, body: &str) -> String {
    let what = match code {
        400 => {
            "AssemblyAI refused the request settings (check [assemblyai] language_codes, \
                stt_prompt, llm_instruction and rewrite_mode)"
        }
        401 => "AssemblyAI rejected the API key",
        402 => "the AssemblyAI account is out of credit",
        403 => "the AssemblyAI API key has no access to the Dictation API",
        413 => "the recording is too long for AssemblyAI (20 minutes at most)",
        415 => "AssemblyAI cannot read the audio format",
        429 => "AssemblyAI rate limit reached",
        502 | 504 => "AssemblyAI could not reach its transcription service; try again",
        503 => "AssemblyAI is over capacity; try again shortly",
        500..=599 => "AssemblyAI had a server error",
        _ => "AssemblyAI returned an error",
    };
    let detail = truncate(error_detail(body).trim());
    if detail.is_empty() {
        format!("{what} (HTTP {code})")
    } else {
        format!("{what} (HTTP {code}): {detail}")
    }
}

/// The reason in an error body. AssemblyAI answers with one of two shapes:
/// `{"error", "error_code"}` for a malformed request and server trouble,
/// and `{"status", "title", "detail"}` for a refused setting, the key and
/// limits. Anything else is passed on as it came.
fn error_detail(body: &str) -> String {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(body) else {
        return body.to_string();
    };
    let text = |name: &str| {
        json.get(name)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|v| !v.is_empty())
    };
    if let Some(error) = text("error") {
        return match text("error_code") {
            Some(code) => format!("{error} ({code})"),
            None => error.to_string(),
        };
    }
    match (text("title"), text("detail")) {
        (Some(title), Some(detail)) if !detail.starts_with(title) => format!("{title}: {detail}"),
        (_, Some(detail)) => detail.to_string(),
        (Some(title), None) => title.to_string(),
        (None, None) => body.to_string(),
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
                400..=403 => TranscribeError::ConfigError(message),
                _ => TranscribeError::RemoteError(message),
            }
        }
        ureq::Error::Transport(transport) => {
            TranscribeError::NetworkError(format!("AssemblyAI request failed: {transport}"))
        }
    }
}

impl Transcriber for AssemblyAiTranscriber {
    fn transcribe(&self, samples: &[f32]) -> Result<String, TranscribeError> {
        if samples.is_empty() {
            return Err(TranscribeError::AudioFormat("Empty audio buffer".into()));
        }
        let start = std::time::Instant::now();
        let wav = Self::encode_wav(samples)?;
        let (boundary, body) = self.build_multipart(&wav);
        let response = self.post(&boundary, &body).map_err(map_request_error)?;
        let body = response.into_string().map_err(|e| {
            TranscribeError::NetworkError(format!("Failed to read AssemblyAI response: {e}"))
        })?;
        let text = self.pick_transcript(&body)?;
        tracing::info!(
            "AssemblyAI transcription completed in {:.2}s ({} chars)",
            start.elapsed().as_secs_f32(),
            text.chars().count()
        );
        Ok(text)
    }

    fn set_vocabulary(&self, terms: &[String]) {
        if let Ok(mut active) = self.active_vocabulary.lock() {
            active.clear();
            active.extend_from_slice(terms);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// Serializes the tests that read or change the key variables.
    fn env_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: Mutex<()> = Mutex::new(());
        LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn clear_key_env() {
        for var in crate::config::ASSEMBLYAI_API_KEY_ENV_VARS {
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

    fn transcriber_with(config: AssemblyAiConfig) -> AssemblyAiTranscriber {
        let _guard = env_lock();
        clear_key_env();
        AssemblyAiTranscriber::new(&AssemblyAiConfig {
            api_key_file: Some(key_file("aai-test-key\n")),
            ..config
        })
        .unwrap()
    }

    fn transcriber(endpoint: &str) -> AssemblyAiTranscriber {
        transcriber_with(AssemblyAiConfig {
            endpoint: endpoint.into(),
            ..Default::default()
        })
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
        (format!("http://{address}/v1/transcribe"), handle)
    }

    fn split(request: &[u8]) -> (String, String) {
        let header_end = request.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        (
            String::from_utf8_lossy(&request[..header_end]).to_lowercase(),
            String::from_utf8_lossy(&request[header_end..]).into_owned(),
        )
    }

    #[test]
    fn plain_http_is_refused_except_on_loopback() {
        for endpoint in ["http://dictation.assemblyai.com/v1/transcribe", "ftp://x/"] {
            assert!(checked_endpoint(endpoint).is_err(), "{endpoint}");
        }
        for endpoint in [
            ASSEMBLYAI_DEFAULT,
            "http://127.0.0.1:9/v1/transcribe",
            "http://localhost/v1/transcribe",
        ] {
            assert!(checked_endpoint(endpoint).is_ok(), "{endpoint}");
        }
    }

    const ASSEMBLYAI_DEFAULT: &str = crate::config::ASSEMBLYAI_DEFAULT_ENDPOINT;

    #[test]
    fn environment_key_wins_over_the_key_file() {
        let _guard = env_lock();
        clear_key_env();
        let config = AssemblyAiConfig {
            api_key_file: Some(key_file("file-key")),
            ..Default::default()
        };
        assert_eq!(
            AssemblyAiTranscriber::new(&config).unwrap().api_key,
            "file-key"
        );
        std::env::set_var("ASSEMBLYAI_API_KEY", "provider-key");
        let key = AssemblyAiTranscriber::new(&config).unwrap().api_key;
        clear_key_env();
        assert_eq!(key, "provider-key");
    }

    /// With no key anywhere, the error names every way to set one. The
    /// environment is supplied, so a key on the machine running the tests
    /// cannot answer.
    #[test]
    fn missing_key_names_every_way_to_set_one() {
        let scratch = tempfile::tempdir().unwrap();
        let home = scratch.path().display().to_string();
        let message = crate::config::ASSEMBLYAI_KEY
            .resolve_with(None, |var| (var == "HOME").then(|| home.clone()))
            .unwrap_err()
            .to_string();
        assert!(message.contains("ASSEMBLYAI_API_KEY"), "{message}");
        assert!(message.contains("[assemblyai] api_key_file"), "{message}");
        assert!(message.contains("voxtype/keys/assemblyai"), "{message}");
    }

    #[test]
    fn debug_output_never_contains_the_key() {
        let t = transcriber(ASSEMBLYAI_DEFAULT);
        let debug = format!("{t:?}");
        assert!(!debug.contains("aai-test-key"), "{debug}");
        assert!(debug.contains("<redacted>"), "{debug}");
    }

    #[test]
    fn posts_audio_with_the_bare_key_and_types_the_cleaned_transcript() {
        let (url, server) = spawn_server(
            "200 OK",
            r#"{"text":"um so I I think it works","llm_response":" I think it works. "}"#,
        );
        let t = transcriber(&url);
        assert_eq!(
            t.transcribe(&[0.25_f32; 1600]).unwrap(),
            "I think it works."
        );

        let (headers, body) = split(&server.join().unwrap());
        assert!(headers.starts_with("post /v1/transcribe "), "{headers}");
        assert!(
            headers.contains("\r\nauthorization: aai-test-key\r\n"),
            "{headers}"
        );
        assert!(headers.contains("content-type: multipart/form-data; boundary="));
        assert!(
            body.contains("name=\"audio\"; filename=\"audio.wav\""),
            "{body}"
        );
        assert!(
            body.contains("Content-Type: audio/wav\r\n\r\nRIFF"),
            "{body}"
        );
        // Nothing to configure, so no config part.
        assert!(!body.contains("name=\"config\""), "{body}");
    }

    #[test]
    fn vocabulary_and_languages_go_in_the_config_part_before_the_audio() {
        let (url, server) = spawn_server("200 OK", r#"{"text":"Voxtype","llm_response":""}"#);
        let t = transcriber_with(AssemblyAiConfig {
            endpoint: url,
            language_codes: vec!["en".into(), "es".into()],
            ..Default::default()
        });
        t.set_vocabulary(&["Voxtype".into(), " ".into(), "Hyprland".into()]);
        // An empty llm_response falls back to the verbatim text.
        assert_eq!(t.transcribe(&[0.1_f32; 160]).unwrap(), "Voxtype");

        let (_, body) = split(&server.join().unwrap());
        let config = body.find("name=\"config\"").expect("config part");
        let audio = body.find("name=\"audio\"").unwrap();
        assert!(config < audio, "{body}");
        let json_start = body[config..].find("\r\n\r\n").unwrap() + config + 4;
        let json_end = body[json_start..].find("\r\n").unwrap() + json_start;
        let sent: serde_json::Value = serde_json::from_str(&body[json_start..json_end]).unwrap();
        assert_eq!(
            sent,
            serde_json::json!({
                "keyterms_prompt": ["Voxtype", "Hyprland"],
                "language_codes": ["en", "es"],
            })
        );
    }

    #[test]
    fn cleanup_off_types_the_words_as_spoken() {
        let (url, server) = spawn_server(
            "200 OK",
            r#"{"text":"um it works","llm_response":"It works."}"#,
        );
        let t = transcriber_with(AssemblyAiConfig {
            endpoint: url,
            cleanup: false,
            ..Default::default()
        });
        assert_eq!(t.transcribe(&[0.1_f32; 160]).unwrap(), "um it works");
        server.join().unwrap();
    }

    #[test]
    fn a_response_without_text_is_an_error() {
        let (url, server) = spawn_server("200 OK", r#"{"words":[]}"#);
        let t = transcriber(&url);
        let error = t.transcribe(&[0.1_f32; 160]).unwrap_err();
        assert!(matches!(error, TranscribeError::RemoteError(_)), "{error}");
        server.join().unwrap();
    }

    #[test]
    fn http_errors_say_what_to_fix_without_the_key() {
        for (status, expect, config_error) in [
            ("401 Unauthorized", "rejected the API key", true),
            ("402 Payment Required", "out of credit", true),
            ("429 Too Many Requests", "rate limit", false),
            ("500 Internal Server Error", "server error", false),
        ] {
            let (url, server) = spawn_server(status, r#"{"error":"nope"}"#);
            let t = transcriber(&url);
            let error = t.transcribe(&[0.1_f32; 160]).unwrap_err();
            let message = error.to_string();
            assert!(message.contains(expect), "{status}: {message}");
            assert!(message.contains("nope"), "{status}: {message}");
            assert!(!message.contains("aai-test-key"), "{status}: {message}");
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
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let t = transcriber(&format!("http://127.0.0.1:{port}/v1/transcribe"));
        let error = t.transcribe(&[0.1_f32; 160]).unwrap_err();
        assert!(matches!(error, TranscribeError::NetworkError(_)), "{error}");
    }

    #[test]
    fn too_many_terms_are_cut_to_the_limit() {
        let t = transcriber(ASSEMBLYAI_DEFAULT);
        let terms: Vec<String> = (0..500).map(|n| format!("term{n}")).collect();
        t.set_vocabulary(&terms);
        let config = t.request_config().unwrap();
        assert_eq!(config["keyterms_prompt"].as_array().unwrap().len(), 100);

        // Long terms stop at 8000 characters in all.
        let long: Vec<String> = (0..50).map(|n| format!("{n:0>500}")).collect();
        t.set_vocabulary(&long);
        let config = t.request_config().unwrap();
        let sent = config["keyterms_prompt"].as_array().unwrap();
        assert_eq!(sent.len(), 16);
        let chars: usize = sent.iter().map(|t| t.as_str().unwrap().len()).sum();
        assert!(chars <= 8000, "{chars}");
    }

    /// The prompt and rewrite settings go in the config part under their
    /// documented names, and nothing else is added.
    #[test]
    fn prompt_and_rewrite_settings_are_sent_by_their_names() {
        let t = transcriber_with(AssemblyAiConfig {
            stt_prompt: Some(" A talk about Hyprland. ".into()),
            llm_instruction: Some("Rewrite as a bulleted list".into()),
            rewrite_mode: Some("fast".into()),
            ..Default::default()
        });
        assert_eq!(
            t.request_config().unwrap(),
            serde_json::json!({
                "stt_prompt": "A talk about Hyprland.",
                "llm_instruction": "Rewrite as a bulleted list",
                "rewrite_mode": "fast",
            })
        );
    }

    /// A setting AssemblyAI would refuse stops the engine at startup.
    #[test]
    fn settings_assemblyai_refuses_stop_the_engine() {
        let _guard = env_lock();
        clear_key_env();
        let config = AssemblyAiConfig {
            api_key_file: Some(key_file("aai-test-key")),
            rewrite_mode: Some("slow".into()),
            ..Default::default()
        };
        let error = AssemblyAiTranscriber::new(&config).unwrap_err();
        assert!(matches!(error, TranscribeError::ConfigError(_)), "{error}");
        assert!(check_config(&config).is_err());
    }

    /// A failed rewrite answers 200 with a null llm_response: the words as
    /// spoken are typed.
    #[test]
    fn a_null_llm_response_types_the_text() {
        let (url, server) = spawn_server(
            "200 OK",
            r#"{"text":"it works","llm_response":null,"llm_error":"timeout"}"#,
        );
        let t = transcriber(&url);
        assert_eq!(t.transcribe(&[0.1_f32; 160]).unwrap(), "it works");
        server.join().unwrap();
    }

    /// Both error shapes reach the message: error/error_code and
    /// status/title/detail.
    #[test]
    fn both_error_shapes_are_read() {
        assert_eq!(
            error_detail(r#"{"error":"Config must come first","error_code":"bad_request"}"#),
            "Config must come first (bad_request)"
        );
        assert_eq!(
            error_detail(r#"{"status":413,"title":"Audio Too Large","detail":"Over 20 minutes"}"#),
            "Audio Too Large: Over 20 minutes"
        );
        assert_eq!(
            error_detail(r#"{"status":401,"title":"Unauthorized","detail":"Invalid API key"}"#),
            "Unauthorized: Invalid API key"
        );
        assert_eq!(error_detail("upstream down"), "upstream down");

        let (url, server) = spawn_server(
            "400 Bad Request",
            r#"{"status":400,"title":"Bad Request","detail":"Unknown field 'others'"}"#,
        );
        let t = transcriber(&url);
        let error = t.transcribe(&[0.1_f32; 160]).unwrap_err();
        assert!(matches!(error, TranscribeError::ConfigError(_)), "{error}");
        assert!(
            error.to_string().contains("Unknown field 'others'"),
            "{error}"
        );
        server.join().unwrap();

        let (url, server) = spawn_server(
            "503 Service Unavailable",
            r#"{"error":"Try again later","error_code":"capacity_exceeded"}"#,
        );
        let t = transcriber(&url);
        let message = t.transcribe(&[0.1_f32; 160]).unwrap_err().to_string();
        assert!(message.contains("over capacity"), "{message}");
        assert!(message.contains("capacity_exceeded"), "{message}");
        server.join().unwrap();
    }
}
