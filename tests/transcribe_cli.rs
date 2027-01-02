//! Integration tests for `voxtype transcribe --format json` (#700) and
//! `voxtype transcribe --result-json <PATH>` (#1152).
//!
//! Runs the compiled `voxtype` binary against a local loopback mock OpenAI-compatible
//! Whisper endpoint and isolated temporary `XDG_RUNTIME_DIR` + config files so tests
//! are deterministic, fast, and never touch the host's live daemon or models.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::{Duration, Instant};
use tempfile::TempDir;

const SERVER_TIMEOUT: Duration = Duration::from_secs(10);

fn voxtype_bin() -> &'static str {
    env!("CARGO_BIN_EXE_voxtype")
}

fn base_cmd(runtime_dir: &Path, config_path: &Path) -> Command {
    let mut cmd = Command::new(voxtype_bin());
    cmd.env("XDG_RUNTIME_DIR", runtime_dir)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("VOXTYPE_CONFIG")
        .env_remove("VOXTYPE_ENGINE")
        .env_remove("VOXTYPE_MODEL")
        .env_remove("VOXTYPE_LANGUAGE")
        .env_remove("VOXTYPE_WHISPER_MODE")
        .env_remove("VOXTYPE_REMOTE_ENDPOINT")
        .arg("-c")
        .arg(config_path);
    cmd
}

fn write_wav(path: &Path, duration_secs: f32) {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec).unwrap();
    let count = (duration_secs * 16000.0).round() as usize;
    // Non-silent sine wave so VAD (if enabled) or decoders see realistic PCM.
    for i in 0..count {
        let t = i as f32 / 16000.0;
        let sample = ((t * 440.0 * std::f32::consts::TAU).sin() * 8000.0) as i16;
        writer.write_sample(sample).unwrap();
    }
    writer.finalize().unwrap();
}

fn write_silent_wav(path: &Path, duration_secs: f32) {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec).unwrap();
    let count = (duration_secs * 16000.0).round() as usize;
    for _ in 0..count {
        writer.write_sample(0i16).unwrap();
    }
    writer.finalize().unwrap();
}

fn read_http_request(stream: &mut std::net::TcpStream) -> std::io::Result<Vec<u8>> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut buf = Vec::new();
    let mut header_end = None;
    let mut content_length = 0usize;
    let mut chunk = [0u8; 4096];

    loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if header_end.is_none() {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                header_end = Some(pos + 4);
                let headers = String::from_utf8_lossy(&buf[..pos]);
                for line in headers.lines() {
                    if let Some((k, v)) = line.split_once(':') {
                        if k.eq_ignore_ascii_case("content-length") {
                            content_length = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
            }
        }
        if let Some(end) = header_end {
            if buf.len() >= end + content_length {
                break;
            }
        }
    }
    Ok(buf)
}

struct MockServer {
    endpoint: String,
    requests: Arc<AtomicUsize>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MockServer {
    fn start(replies: Vec<(u16, String)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let requests = Arc::new(AtomicUsize::new(0));
        let req_count = requests.clone();

        let handle = std::thread::spawn(move || {
            for (status, body) in replies {
                let deadline = Instant::now() + SERVER_TIMEOUT;
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            if Instant::now() > deadline {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(e) => panic!("mock accept failed: {e}"),
                    }
                };
                // On macOS/BSD, accepted sockets inherit O_NONBLOCK from the listener.
                let _ = stream.set_nonblocking(false);
                if read_http_request(&mut stream).is_err() {
                    continue;
                }
                req_count.fetch_add(1, Ordering::SeqCst);
                let reason = if status == 200 { "OK" } else { "Error" };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.flush();
            }
        });

        Self {
            endpoint: format!("http://{addr}"),
            requests,
            handle: Some(handle),
        }
    }

    fn join(mut self) -> usize {
        if let Some(h) = self.handle.take() {
            h.join().unwrap();
        }
        self.requests.load(Ordering::SeqCst)
    }
}

fn write_remote_config(dir: &Path, endpoint: &str, extra: &str) -> PathBuf {
    let cfg = dir.join("config.toml");
    std::fs::write(
        &cfg,
        format!(
            r#"
engine = "whisper"

[whisper]
mode = "remote"
remote_endpoint = "{endpoint}"
language = "en"

{extra}
"#
        ),
    )
    .unwrap();
    cfg
}

#[test]
fn transcribe_format_json_emits_segment_timestamps_and_routes_diagnostics_to_stderr() {
    let tmp = TempDir::new().unwrap();
    let xdg = tmp.path().join("run");
    std::fs::create_dir_all(&xdg).unwrap();
    let wav = tmp.path().join("sample.wav");
    write_wav(&wav, 4.5);

    let body = r#"{
        "text": "Hello vox type. Second sentence question mark",
        "segments": [
            {"id": 0, "start": 0.0, "end": 2.1, "text": " Hello vox type."},
            {"id": 1, "start": 2.4, "end": 4.2, "text": " Second sentence question mark"}
        ]
    }"#;
    let server = MockServer::start(vec![(200, body.to_string())]);
    let cfg = write_remote_config(
        tmp.path(),
        &server.endpoint,
        r#"
[text]
spoken_punctuation = true

[text.replacements]
"vox type" = "voxtype"
"#,
    );

    let out = base_cmd(&xdg, &cfg)
        .args(["transcribe", "--format", "json"])
        .arg(&wav)
        .output()
        .unwrap();

    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(server.join(), 1);

    // stdout must be pure valid JSON array matching the #700 contract.
    let stdout = String::from_utf8_lossy(&out.stdout);
    let segments: serde_json::Value =
        serde_json::from_str(&stdout).expect("stdout must be valid JSON");
    assert_eq!(
        segments,
        serde_json::json!([
            {"start": 0.0, "end": 2.1, "text": "Hello voxtype."},
            {"start": 2.4, "end": 4.2, "text": "Second sentence?"}
        ])
    );

    // Diagnostics must go to stderr, never stdout.
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("Loading audio file"),
        "expected diagnostics on stderr, got: {stderr}"
    );
}

#[test]
fn transcribe_format_json_degrades_when_engine_returns_no_segments() {
    let tmp = TempDir::new().unwrap();
    let xdg = tmp.path().join("run");
    std::fs::create_dir_all(&xdg).unwrap();
    let wav = tmp.path().join("clip.wav");
    write_wav(&wav, 3.5);

    // First reply: plain JSON without a `segments` field.
    // Second reply: `segments: []` alongside non-empty `text`.
    let server = MockServer::start(vec![
        (200, r#"{"text": " Plain text only. "}"#.to_string()),
        (
            200,
            r#"{"text": " Empty segments list. ", "segments": []}"#.to_string(),
        ),
    ]);
    let cfg = write_remote_config(tmp.path(), &server.endpoint, "");

    for expected_text in ["Plain text only.", "Empty segments list."] {
        let out = base_cmd(&xdg, &cfg)
            .args(["transcribe", "--format", "json"])
            .arg(&wav)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            parsed,
            serde_json::json!([
                {"start": 0.0, "end": 3.5, "text": expected_text}
            ])
        );
    }
    assert_eq!(server.join(), 2);
}

#[test]
fn transcribe_format_json_emits_empty_array_for_empty_and_silent_audio() {
    let tmp = TempDir::new().unwrap();
    let xdg = tmp.path().join("run");
    std::fs::create_dir_all(&xdg).unwrap();

    // Case 1: 0-byte file
    let empty_file = tmp.path().join("empty.wav");
    std::fs::write(&empty_file, []).unwrap();
    let cfg_vad = tmp.path().join("vad.toml");
    std::fs::write(
        &cfg_vad,
        r#"
[vad]
enabled = true
backend = "energy"
"#,
    )
    .unwrap();

    let out = base_cmd(&xdg, &cfg_vad)
        .args(["transcribe", "--format", "json"])
        .arg(&empty_file)
        .output()
        .unwrap();
    assert!(out.status.success());
    let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(parsed, serde_json::json!([]));

    // Case 2: silent WAV rejected by VAD
    let silent = tmp.path().join("silent.wav");
    write_silent_wav(&silent, 1.0);
    let out = base_cmd(&xdg, &cfg_vad)
        .args(["transcribe", "--format", "json"])
        .arg(&silent)
        .output()
        .unwrap();
    assert!(out.status.success());
    let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(parsed, serde_json::json!([]));

    // Case 3: engine returns empty transcript
    let wav = tmp.path().join("speech.wav");
    write_wav(&wav, 1.0);
    let server = MockServer::start(vec![(200, r#"{"text":"","segments":[]}"#.to_string())]);
    let cfg_remote = write_remote_config(tmp.path(), &server.endpoint, "");
    let out = base_cmd(&xdg, &cfg_remote)
        .args(["transcribe", "--format", "json"])
        .arg(&wav)
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(server.join(), 1);
    let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(parsed, serde_json::json!([]));
}

#[test]
fn transcribe_format_text_preserves_default_behavior() {
    let tmp = TempDir::new().unwrap();
    let xdg = tmp.path().join("run");
    std::fs::create_dir_all(&xdg).unwrap();
    let wav = tmp.path().join("sample.wav");
    write_wav(&wav, 1.5);

    let server = MockServer::start(vec![
        (200, r#"{"text": "Hello default text."}"#.to_string()),
        (200, r#"{"text": "Hello explicit text."}"#.to_string()),
    ]);
    let cfg = write_remote_config(tmp.path(), &server.endpoint, "");

    // Default (no --format)
    let out_default = base_cmd(&xdg, &cfg)
        .args(["transcribe"])
        .arg(&wav)
        .output()
        .unwrap();
    assert!(out_default.status.success());
    let stdout_default = String::from_utf8_lossy(&out_default.stdout);
    assert!(stdout_default.contains("Loading audio file"));
    assert!(stdout_default.contains("\nHello default text.\n"));

    // Explicit --format text --plain
    let out_plain = base_cmd(&xdg, &cfg)
        .args(["transcribe", "--format", "text", "--plain"])
        .arg(&wav)
        .output()
        .unwrap();
    assert!(out_plain.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out_plain.stdout),
        "Hello explicit text.\n"
    );
    assert_eq!(server.join(), 2);
}

#[test]
fn transcribe_format_json_works_with_raw_stdin_plain_and_output_file() {
    let tmp = TempDir::new().unwrap();
    let xdg = tmp.path().join("run");
    std::fs::create_dir_all(&xdg).unwrap();

    // 1 second of raw 16 kHz mono s16le PCM
    let mut pcm = Vec::with_capacity(32_000);
    for i in 0..16_000 {
        let s = ((i as f32 / 16000.0 * 440.0 * std::f32::consts::TAU).sin() * 6000.0) as i16;
        pcm.extend_from_slice(&s.to_le_bytes());
    }

    let reply =
        r#"{"text":"Streamed line.","segments":[{"start":0.0,"end":1.0,"text":"Streamed line."}]}"#;
    let server = MockServer::start(vec![(200, reply.to_string()), (200, reply.to_string())]);
    let delivered = tmp.path().join("delivered.json");
    let cfg = write_remote_config(
        tmp.path(),
        &server.endpoint,
        &format!(
            r#"
[output]
mode = "file"
file_path = "{}"
file_mode = "overwrite"
"#,
            delivered.display()
        ),
    );

    // Raw stdin + --format json --plain -> pure JSON on stdout
    let mut child = base_cmd(&xdg, &cfg)
        .args(["transcribe", "--raw", "--plain", "--format", "json", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.as_mut().unwrap().write_all(&pcm).unwrap();
    drop(child.stdin.take());
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        parsed,
        serde_json::json!([{"start": 0.0, "end": 1.0, "text": "Streamed line."}])
    );

    // Raw stdin + --format json --output -> JSON delivered to file, stdout empty
    let mut child2 = base_cmd(&xdg, &cfg)
        .args(["transcribe", "--raw", "--format", "json", "--output", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child2.stdin.as_mut().unwrap().write_all(&pcm).unwrap();
    drop(child2.stdin.take());
    let out2 = child2.wait_with_output().unwrap();
    assert!(
        out2.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out2.stderr)
    );
    assert!(
        out2.stdout.is_empty(),
        "stdout must be empty with --output, got: {:?}",
        String::from_utf8_lossy(&out2.stdout)
    );
    let file_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&delivered).unwrap()).unwrap();
    assert_eq!(
        file_json,
        serde_json::json!([{"start": 0.0, "end": 1.0, "text": "Streamed line."}])
    );

    assert_eq!(server.join(), 2);
}

#[test]
fn transcribe_rejects_invalid_format_value() {
    let tmp = TempDir::new().unwrap();
    let xdg = tmp.path().join("run");
    std::fs::create_dir_all(&xdg).unwrap();
    let cfg = tmp.path().join("config.toml");
    std::fs::write(&cfg, "").unwrap();

    let out = base_cmd(&xdg, &cfg)
        .args(["transcribe", "--format", "yaml", "clip.wav"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("text") && stderr.contains("json"),
        "expected possible values in error, got: {stderr}"
    );
}

#[test]
fn transcribe_result_json_writes_versioned_0600_object_and_keeps_stdout_clean() {
    let tmp = TempDir::new().unwrap();
    let xdg = tmp.path().join("run");
    std::fs::create_dir_all(&xdg).unwrap();
    let wav = tmp.path().join("sample.wav");
    write_wav(&wav, 4.5);

    let out_dir = tmp.path().join("results");
    std::fs::create_dir_all(&out_dir).unwrap();
    let result_path = out_dir.join("result.json");

    let body = r#"{
        "text": "Hello vox type. Second line question mark",
        "segments": [
            {"id": 0, "start": 0.0, "end": 2.1, "text": " Hello vox type."},
            {"id": 1, "start": 2.4, "end": 4.2, "text": " Second line question mark"}
        ]
    }"#;
    let server = MockServer::start(vec![(200, body.to_string())]);
    let cfg = write_remote_config(
        tmp.path(),
        &server.endpoint,
        r#"
[text]
spoken_punctuation = true

[text.replacements]
"vox type" = "voxtype"
"#,
    );

    let out = base_cmd(&xdg, &cfg)
        .args(["transcribe", "--result-json"])
        .arg(&result_path)
        .arg(&wav)
        .output()
        .unwrap();

    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(server.join(), 1);

    // Transcript text must stay off stdout; diagnostics go to stderr.
    assert!(
        out.stdout.is_empty(),
        "stdout must be empty with --result-json, got: {:?}",
        String::from_utf8_lossy(&out.stdout)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("Loading audio file"),
        "expected diagnostics on stderr, got: {stderr}"
    );

    // Verify 0600 permissions and no stray temp files in parent dir.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&result_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "expected 0600 mode, got {:o}", mode);
    }
    let dir_entries: Vec<_> = std::fs::read_dir(&out_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(dir_entries, vec!["result.json".to_string()]);

    let parsed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&result_path).unwrap()).unwrap();
    assert_eq!(parsed["schema_version"], 1);
    assert_eq!(parsed["status"], "ok");
    assert_eq!(parsed["engine"], "whisper");
    assert_eq!(
        parsed["raw_text"],
        "Hello vox type. Second line question mark"
    );
    assert_eq!(parsed["text"], "Hello voxtype. Second line?");
    assert_eq!(
        parsed["segments"],
        serde_json::json!([
            {"start": 0.0, "end": 2.1, "text": "Hello voxtype."},
            {"start": 2.4, "end": 4.2, "text": "Second line?"}
        ])
    );
}

#[test]
fn transcribe_result_json_writes_empty_status_on_empty_and_silent_audio() {
    let tmp = TempDir::new().unwrap();
    let xdg = tmp.path().join("run");
    std::fs::create_dir_all(&xdg).unwrap();

    let cfg_vad = tmp.path().join("vad.toml");
    std::fs::write(
        &cfg_vad,
        r#"
engine = "whisper"

[vad]
enabled = true
backend = "energy"
"#,
    )
    .unwrap();

    // Case 1: 0-byte audio file
    let empty_wav = tmp.path().join("empty.wav");
    std::fs::write(&empty_wav, []).unwrap();
    let res_empty = tmp.path().join("res_empty.json");
    let out = base_cmd(&xdg, &cfg_vad)
        .args(["transcribe", "--result-json"])
        .arg(&res_empty)
        .arg(&empty_wav)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stdout.is_empty());
    let parsed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&res_empty).unwrap()).unwrap();
    assert_eq!(
        parsed,
        serde_json::json!({
            "schema_version": 1,
            "status": "empty",
            "engine": "whisper",
            "raw_text": "",
            "text": "",
            "segments": []
        })
    );

    // Case 2: silent WAV rejected by VAD
    let silent_wav = tmp.path().join("silent.wav");
    write_silent_wav(&silent_wav, 1.0);
    let res_silent = tmp.path().join("res_silent.json");
    let out = base_cmd(&xdg, &cfg_vad)
        .args(["transcribe", "--result-json"])
        .arg(&res_silent)
        .arg(&silent_wav)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stdout.is_empty());
    let parsed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&res_silent).unwrap()).unwrap();
    assert_eq!(parsed["schema_version"], 1);
    assert_eq!(parsed["status"], "empty");
    assert_eq!(parsed["raw_text"], "");
    assert_eq!(parsed["text"], "");
    assert_eq!(parsed["segments"], serde_json::json!([]));

    // Case 3: remote engine returns empty transcript
    let wav = tmp.path().join("speech.wav");
    write_wav(&wav, 1.0);
    let server = MockServer::start(vec![(200, r#"{"text":"","segments":[]}"#.to_string())]);
    let cfg_remote = write_remote_config(tmp.path(), &server.endpoint, "");
    let res_asr_empty = tmp.path().join("res_asr_empty.json");
    let out = base_cmd(&xdg, &cfg_remote)
        .args(["transcribe", "--result-json"])
        .arg(&res_asr_empty)
        .arg(&wav)
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(out.stdout.is_empty());
    assert_eq!(server.join(), 1);
    let parsed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&res_asr_empty).unwrap()).unwrap();
    assert_eq!(parsed["status"], "empty");
    assert_eq!(parsed["segments"], serde_json::json!([]));
}

#[test]
fn transcribe_result_json_refuses_to_overwrite_existing_file_before_transcribing() {
    let tmp = TempDir::new().unwrap();
    let xdg = tmp.path().join("run");
    std::fs::create_dir_all(&xdg).unwrap();
    let wav = tmp.path().join("sample.wav");
    write_wav(&wav, 1.0);

    let out_dir = tmp.path().join("results");
    std::fs::create_dir_all(&out_dir).unwrap();
    let existing = out_dir.join("existing.json");
    std::fs::write(&existing, "DO NOT OVERWRITE").unwrap();

    // Start a server with 0 expected requests; if the CLI tried to transcribe
    // before checking the existing target, `requests` would become non-zero.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let cfg = write_remote_config(tmp.path(), &format!("http://{addr}"), "");

    let out = base_cmd(&xdg, &cfg)
        .args(["transcribe", "--result-json"])
        .arg(&existing)
        .arg(&wav)
        .output()
        .unwrap();

    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    assert_eq!(
        std::fs::read_to_string(&existing).unwrap(),
        "DO NOT OVERWRITE"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("overwrite"),
        "expected overwrite refusal on stderr, got: {stderr}"
    );
    // Confirm the mock endpoint received zero connections.
    assert!(
        matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock),
        "transcribe must refuse existing --result-json before contacting backend"
    );
    // No stray temp files in out_dir.
    let dir_entries: Vec<_> = std::fs::read_dir(&out_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(dir_entries, vec!["existing.json".to_string()]);
}

#[test]
fn transcribe_result_json_leaves_no_file_or_temp_on_error() {
    let tmp = TempDir::new().unwrap();
    let xdg = tmp.path().join("run");
    std::fs::create_dir_all(&xdg).unwrap();
    let wav = tmp.path().join("sample.wav");
    write_wav(&wav, 1.0);

    let out_dir = tmp.path().join("results");
    std::fs::create_dir_all(&out_dir).unwrap();

    // Error 1: missing input file
    let res_missing = out_dir.join("missing_input.json");
    let cfg_plain = tmp.path().join("plain.toml");
    std::fs::write(&cfg_plain, "").unwrap();
    let out1 = base_cmd(&xdg, &cfg_plain)
        .args(["transcribe", "--result-json"])
        .arg(&res_missing)
        .arg(tmp.path().join("no_such_audio.wav"))
        .output()
        .unwrap();
    assert!(!out1.status.success());
    assert!(out1.stdout.is_empty());
    assert!(!res_missing.exists());

    // Error 2: remote transcription returns HTTP 500
    let server = MockServer::start(vec![(500, r#"{"error":"backend failure"}"#.to_string())]);
    let cfg_err = write_remote_config(tmp.path(), &server.endpoint, "");
    let res_500 = out_dir.join("backend_error.json");
    let out2 = base_cmd(&xdg, &cfg_err)
        .args(["transcribe", "--result-json"])
        .arg(&res_500)
        .arg(&wav)
        .output()
        .unwrap();
    assert!(!out2.status.success());
    assert!(out2.stdout.is_empty());
    assert!(!res_500.exists());
    assert_eq!(server.join(), 1);

    // Parent dir must be completely empty (no result file, no stray temp file).
    let remaining: Vec<_> = std::fs::read_dir(&out_dir).unwrap().collect();
    assert!(
        remaining.is_empty(),
        "expected no files left on error, found: {remaining:?}"
    );
}

#[test]
fn transcribe_result_json_coexists_cleanly_with_format_json() {
    let tmp = TempDir::new().unwrap();
    let xdg = tmp.path().join("run");
    std::fs::create_dir_all(&xdg).unwrap();
    let wav = tmp.path().join("both.wav");
    write_wav(&wav, 2.5);
    let result_path = tmp.path().join("both_result.json");

    let body = r#"{
        "text": "Both flags together.",
        "segments": [{"start": 0.0, "end": 2.5, "text": "Both flags together."}]
    }"#;
    let server = MockServer::start(vec![(200, body.to_string())]);
    let cfg = write_remote_config(tmp.path(), &server.endpoint, "");

    let out = base_cmd(&xdg, &cfg)
        .args(["transcribe", "--format", "json", "--result-json"])
        .arg(&result_path)
        .arg(&wav)
        .output()
        .unwrap();

    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(server.join(), 1);
    assert!(
        out.stdout.is_empty(),
        "stdout must stay empty when --result-json is set even with --format json, got: {:?}",
        String::from_utf8_lossy(&out.stdout)
    );

    let parsed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&result_path).unwrap()).unwrap();
    assert_eq!(parsed["schema_version"], 1);
    assert_eq!(parsed["status"], "ok");
    assert_eq!(parsed["engine"], "whisper");
    assert_eq!(parsed["raw_text"], "Both flags together.");
    assert_eq!(parsed["text"], "Both flags together.");
    assert_eq!(
        parsed["segments"],
        serde_json::json!([{"start": 0.0, "end": 2.5, "text": "Both flags together."}])
    );
}

#[test]
fn transcribe_result_json_applies_post_process_and_supports_raw_stdin() {
    let tmp = TempDir::new().unwrap();
    let xdg = tmp.path().join("run");
    std::fs::create_dir_all(&xdg).unwrap();
    let result_path = tmp.path().join("stdin_result.json");

    let mut pcm = Vec::with_capacity(16_000 * 2);
    for i in 0..16_000 {
        let s = ((i as f32 / 16000.0 * 440.0 * std::f32::consts::TAU).sin() * 6000.0) as i16;
        pcm.extend_from_slice(&s.to_le_bytes());
    }

    let server = MockServer::start(vec![(
        200,
        r#"{"text":"hello world","segments":[{"start":0.0,"end":1.0,"text":"hello world"}]}"#
            .to_string(),
    )]);
    let cfg = write_remote_config(
        tmp.path(),
        &server.endpoint,
        r#"
[output.post_process]
command = "tr a-z A-Z"
"#,
    );

    let mut child = base_cmd(&xdg, &cfg)
        .args(["transcribe", "--raw", "--result-json"])
        .arg(&result_path)
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.as_mut().unwrap().write_all(&pcm).unwrap();
    drop(child.stdin.take());
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stdout.is_empty());
    assert_eq!(server.join(), 1);

    let parsed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&result_path).unwrap()).unwrap();
    assert_eq!(parsed["schema_version"], 1);
    assert_eq!(parsed["status"], "ok");
    assert_eq!(parsed["raw_text"], "hello world");
    assert_eq!(parsed["text"], "HELLO WORLD");
    assert_eq!(
        parsed["segments"],
        serde_json::json!([{"start": 0.0, "end": 1.0, "text": "HELLO WORLD"}])
    );

    // Re-running against the now-existing result file with stdin `-` refuses
    // immediately before reading stdin.
    let out_dup = base_cmd(&xdg, &cfg)
        .args(["transcribe", "--raw", "--result-json"])
        .arg(&result_path)
        .arg("-")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!out_dup.status.success());
    assert!(out_dup.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out_dup.stderr).contains("overwrite"));
}
