//! wl-ime-type-based text output for Wayland via `zwp_input_method_v2`
//!
//! Commits text directly into the focused `text-input-v3` field through
//! `wl-ime-type` (https://gitlab.freedesktop.org/emersion/wl-ime-type),
//! without synthesizing key presses, touching the clipboard, or requiring a
//! running IME daemon like fcitx5.
//!
//! How `wl-ime-type` works: it binds `zwp_input_method_v2` on the seat and
//! waits for the compositor's `activate` event (which only arrives when a
//! `text-input-v3` field has focus), then calls `commit_string` + `commit`
//! and exits, releasing the input method. Because it waits indefinitely when
//! no compatible text field has focus (for example on an XWayland window or
//! desktop background), each invocation runs with a bounded timeout and a
//! timeout on the first chunk maps to [`OutputError::NoTextField`] so the
//! fallback chain advances cleanly.
//!
//! Opt-in only: it is never in the default chain. Users select it with
//! `driver_order = ["wl-ime-type", "clipboard"]`.

use super::TextOutput;
use crate::error::OutputError;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

/// Maximum UTF-8 byte length per `wl-ime-type` invocation.
///
/// libwayland enforces `WL_MAX_MESSAGE_SIZE` (4096 bytes) per protocol
/// message. A `zwp_input_method_v2::commit_string` request adds a header,
/// length word, trailing NUL byte, and 4-byte padding, leaving ~4080 bytes
/// for string payload. Capping chunks at 4000 bytes stays safely below the
/// wire limit while keeping normal dictations in a single invocation.
pub const MAX_CHUNK_BYTES: usize = 4000;

/// Split `text` into non-empty UTF-8 chunks of at most `max_bytes` bytes.
///
/// Never splits inside a multi-byte UTF-8 character, and prefers breaking
/// after whitespace inside the chunk when available so words stay intact
/// while preserving exact byte-for-byte concatenation (`chunks.concat() == text`).
pub fn split_utf8_chunks(text: &str, max_bytes: usize) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }

    let limit = max_bytes.max(1);
    let mut chunks = Vec::new();
    let mut rest = text;

    while !rest.is_empty() {
        if rest.len() <= limit {
            chunks.push(rest);
            break;
        }

        let mut boundary = limit;
        while boundary > 0 && !rest.is_char_boundary(boundary) {
            boundary -= 1;
        }

        if boundary == 0 {
            // A single scalar value exceeds `limit`; emit it intact so we
            // never split a UTF-8 code point or stall.
            boundary = rest.chars().next().map_or(rest.len(), char::len_utf8);
        } else if let Some(ws_idx) = rest[..boundary].rfind(char::is_whitespace) {
            if ws_idx > 0 {
                let ws_len = rest[ws_idx..].chars().next().map_or(1, char::len_utf8);
                let candidate = ws_idx + ws_len;
                if candidate <= boundary {
                    boundary = candidate;
                }
            }
        }

        let (chunk, tail) = rest.split_at(boundary);
        chunks.push(chunk);
        rest = tail;
    }

    chunks
}

/// `wl-ime-type`-based text output.
pub struct WlImeTypeOutput {
    /// The `wl-ime-type` executable (`wl-ime-type` from PATH, or a fake in tests)
    program: PathBuf,
    /// Delay before committing text in milliseconds
    pre_type_delay_ms: u32,
    /// Whether Enter should be sent after output. `input-method-v2` cannot
    /// synthesize key presses, so when enabled we step aside so the fallback
    /// chain can honor `auto_submit`.
    auto_submit: bool,
    /// Text to append after transcription
    append_text: Option<String>,
    /// Per-chunk timeout before treating focus as missing
    timeout: Duration,
    /// Maximum UTF-8 bytes per invocation (overridable in tests)
    max_chunk_bytes: usize,
}

impl WlImeTypeOutput {
    /// Create a new `wl-ime-type` output driver.
    pub fn new(
        pre_type_delay_ms: u32,
        auto_submit: bool,
        append_text: Option<String>,
        timeout_ms: u64,
    ) -> Self {
        Self {
            program: PathBuf::from("wl-ime-type"),
            pre_type_delay_ms,
            auto_submit,
            append_text,
            timeout: Duration::from_millis(timeout_ms.max(1)),
            max_chunk_bytes: MAX_CHUNK_BYTES,
        }
    }

    /// Use `program` instead of `wl-ime-type` from PATH. Tests point this at a
    /// fake script so nothing touches a real Wayland session.
    #[cfg(test)]
    fn with_program(mut self, program: impl Into<PathBuf>) -> Self {
        self.program = program.into();
        self
    }

    #[cfg(test)]
    fn with_max_chunk_bytes(mut self, max_chunk_bytes: usize) -> Self {
        self.max_chunk_bytes = max_chunk_bytes;
        self
    }

    fn program_exists(&self) -> bool {
        if self.program.components().count() > 1 {
            self.program.is_file()
        } else {
            which::which(&self.program).is_ok()
        }
    }

    /// Build argv for a single chunk: `--` terminates `getopt` parsing so text
    /// beginning with `-` is committed verbatim rather than rejected as a flag.
    fn args<'a>(&self, chunk: &'a str) -> [&'a str; 2] {
        ["--", chunk]
    }
}

#[async_trait::async_trait]
impl TextOutput for WlImeTypeOutput {
    async fn output(&self, text: &str) -> Result<(), OutputError> {
        if text.is_empty() {
            return Ok(());
        }

        let payload = match &self.append_text {
            Some(append) if !append.is_empty() => format!("{text}{append}"),
            _ => text.to_string(),
        };
        if payload.is_empty() {
            return Ok(());
        }

        if self.auto_submit {
            return Err(OutputError::InjectionFailed(
                "wl-ime-type cannot press Enter; stepping aside because auto_submit is enabled"
                    .to_string(),
            ));
        }

        if payload.contains('\n') || payload.contains('\r') {
            return Err(OutputError::InjectionFailed(
                "wl-ime-type does not support embedded line breaks".to_string(),
            ));
        }

        if self.pre_type_delay_ms > 0 {
            tracing::debug!(
                "wl-ime-type: sleeping {}ms before committing",
                self.pre_type_delay_ms
            );
            tokio::time::sleep(Duration::from_millis(self.pre_type_delay_ms as u64)).await;
        }

        let chunks = split_utf8_chunks(&payload, self.max_chunk_bytes);
        let total = chunks.len();
        for (idx, chunk) in chunks.iter().enumerate() {
            tracing::debug!(
                "Running: wl-ime-type chunk {}/{} ({} bytes)",
                idx + 1,
                total,
                chunk.len()
            );

            let child = Command::new(&self.program)
                .args(self.args(chunk))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .output();

            let output = match tokio::time::timeout(self.timeout, child).await {
                Ok(Ok(out)) => out,
                Ok(Err(e)) => {
                    return if e.kind() == std::io::ErrorKind::NotFound {
                        Err(OutputError::WlImeTypeNotFound)
                    } else {
                        Err(OutputError::InjectionFailed(format!(
                            "wl-ime-type failed to spawn: {e}"
                        )))
                    };
                }
                Err(_) => {
                    if idx == 0 {
                        tracing::debug!(
                            "wl-ime-type timed out after {}ms waiting for text-input-v3 activation",
                            self.timeout.as_millis()
                        );
                        return Err(OutputError::NoTextField);
                    }
                    return Err(OutputError::InjectionFailed(format!(
                        "wl-ime-type timed out after {}ms on chunk {}/{}",
                        self.timeout.as_millis(),
                        idx + 1,
                        total
                    )));
                }
            };

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let detail = stderr.trim();
                let msg = if detail.is_empty() {
                    format!("wl-ime-type exited with {}", output.status)
                } else {
                    format!("wl-ime-type failed: {detail}")
                };
                return Err(OutputError::InjectionFailed(msg));
            }
        }

        tracing::info!(
            "Text committed via wl-ime-type ({} chars, {} chunk{})",
            text.chars().count(),
            total,
            if total == 1 { "" } else { "s" }
        );
        Ok(())
    }

    async fn is_available(&self) -> bool {
        super::session::detect() == super::session::DisplaySession::Wayland && self.program_exists()
    }

    fn name(&self) -> &'static str {
        "wl-ime-type"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn driver(auto_submit: bool, append: Option<&str>, timeout_ms: u64) -> WlImeTypeOutput {
        WlImeTypeOutput::new(0, auto_submit, append.map(str::to_string), timeout_ms)
    }

    /// A fake `wl-ime-type` script that records each invocation's argument
    /// count and arguments to `calls.log` and appends the committed text
    /// (`$2`) to `committed.log`, then runs `body`.
    fn fake_wl_ime_type(dir: &std::path::Path, body: &str) -> (PathBuf, PathBuf, PathBuf) {
        let calls_log = dir.join("calls.log");
        let committed_log = dir.join("committed.log");
        let script = dir.join("wl-ime-type");
        let content = format!(
            "#!/bin/sh\n\
             echo \"argc=$#\" >> '{calls}'\n\
             for a in \"$@\"; do printf '%s\\n' \"$a\" >> '{calls}'; done\n\
             if [ \"$1\" = \"--\" ] && [ \"$#\" -eq 2 ]; then printf '%s' \"$2\" >> '{committed}'; fi\n\
             {body}\n",
            calls = calls_log.display(),
            committed = committed_log.display(),
        );
        crate::test_support::write_script(&script, &content);
        (script, calls_log, committed_log)
    }

    #[test]
    fn split_utf8_chunks_handles_empty_short_and_exact_limits() {
        assert!(split_utf8_chunks("", 4000).is_empty());
        assert_eq!(split_utf8_chunks("hello", 4000), vec!["hello"]);
        assert_eq!(split_utf8_chunks("abcd", 4), vec!["abcd"]);
        assert_eq!(split_utf8_chunks("abcde", 4), vec!["abcd", "e"]);
    }

    #[test]
    fn split_utf8_chunks_prefers_whitespace_and_preserves_exact_text() {
        let text = "hello world from wayland";
        let chunks = split_utf8_chunks(text, 10);
        assert_eq!(chunks, vec!["hello ", "world ", "from ", "wayland"]);
        assert_eq!(chunks.concat(), text);
        assert!(chunks.iter().all(|c| !c.is_empty() && c.len() <= 10));
    }

    #[test]
    fn split_utf8_chunks_never_splits_multibyte_utf8_characters() {
        // 2-byte Cyrillic, 3-byte CJK, and 4-byte emoji without spaces.
        for (sample, max_bytes) in [
            ("ПриветМирТестирование".repeat(50), 17),
            ("日本語のテスト文字列".repeat(50), 11),
            ("🚀🎉🔥✨🌟".repeat(40), 9),
            ("Привет, мир! 🚀 日本語 ".repeat(250), MAX_CHUNK_BYTES),
        ] {
            let chunks = split_utf8_chunks(&sample, max_bytes);
            assert!(
                chunks.len() > 1,
                "expected splitting for len {}",
                sample.len()
            );
            for chunk in &chunks {
                assert!(!chunk.is_empty());
                assert!(
                    chunk.len() <= max_bytes,
                    "chunk {} bytes exceeded limit {}",
                    chunk.len(),
                    max_bytes
                );
                assert!(std::str::from_utf8(chunk.as_bytes()).is_ok());
            }
            assert_eq!(chunks.concat(), sample);
        }

        // Even a limit smaller than a single 4-byte character makes forward progress.
        let emoji = "🚀🎉";
        assert_eq!(split_utf8_chunks(emoji, 2), vec!["🚀", "🎉"]);
    }

    #[test]
    fn args_always_prefix_with_double_dash() {
        let d = driver(false, None, 2000);
        assert_eq!(d.args("-s"), ["--", "-s"]);
        assert_eq!(d.args("--help"), ["--", "--help"]);
        assert_eq!(d.args("Привет"), ["--", "Привет"]);
    }

    #[tokio::test]
    async fn commits_text_including_leading_dash_and_append_text() {
        let dir = tempfile::tempdir().unwrap();
        let (prog, calls_log, committed_log) = fake_wl_ime_type(dir.path(), "exit 0");
        let d = driver(false, Some(" "), 2000).with_program(&prog);
        d.output("-v hello").await.unwrap();

        assert_eq!(
            std::fs::read_to_string(&calls_log).unwrap(),
            "argc=2\n--\n-v hello \n"
        );
        assert_eq!(
            std::fs::read_to_string(&committed_log).unwrap(),
            "-v hello "
        );
    }

    #[tokio::test]
    async fn long_multibyte_text_commits_across_multiple_utf8_safe_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let (prog, calls_log, committed_log) = fake_wl_ime_type(dir.path(), "exit 0");
        let d = driver(false, None, 2000)
            .with_program(&prog)
            .with_max_chunk_bytes(16);
        let text = "Привет мир 🚀 тест длинной строки";
        d.output(text).await.unwrap();

        assert_eq!(std::fs::read_to_string(&committed_log).unwrap(), text);
        let call_count = std::fs::read_to_string(&calls_log)
            .unwrap()
            .lines()
            .filter(|l| *l == "argc=2")
            .count();
        assert!(
            call_count >= 3,
            "expected multiple chunks, got {call_count}"
        );
    }

    #[tokio::test]
    async fn steps_aside_when_auto_submit_is_enabled() {
        let dir = tempfile::tempdir().unwrap();
        let (prog, calls_log, _) = fake_wl_ime_type(dir.path(), "exit 0");
        let d = driver(true, None, 2000).with_program(&prog);
        let err = d.output("hello").await.unwrap_err();
        assert!(
            matches!(err, OutputError::InjectionFailed(ref msg) if msg.contains("auto_submit")),
            "got {err:?}"
        );
        assert!(
            !calls_log.exists(),
            "wl-ime-type must not be spawned when stepping aside for auto_submit"
        );
    }

    #[tokio::test]
    async fn steps_aside_when_text_or_append_contains_newline() {
        let dir = tempfile::tempdir().unwrap();
        let (prog, calls_log, _) = fake_wl_ime_type(dir.path(), "exit 0");

        let d = driver(false, None, 2000).with_program(&prog);
        let err = d.output("line one\nline two").await.unwrap_err();
        assert!(
            matches!(err, OutputError::InjectionFailed(_)),
            "got {err:?}"
        );
        assert!(!calls_log.exists());

        let err = d.output("line one\rline two").await.unwrap_err();
        assert!(
            matches!(err, OutputError::InjectionFailed(_)),
            "got {err:?}"
        );
        assert!(!calls_log.exists());

        let d_append_nl = driver(false, Some("\n"), 2000).with_program(&prog);
        let err = d_append_nl.output("single line").await.unwrap_err();
        assert!(
            matches!(err, OutputError::InjectionFailed(_)),
            "got {err:?}"
        );
        assert!(!calls_log.exists());
    }

    #[tokio::test]
    async fn timeout_on_first_chunk_maps_to_no_text_field() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("wl-ime-type");
        crate::test_support::write_script(&script, "#!/bin/sh\nexec sleep 30\n");

        let d = driver(false, None, 100).with_program(&script);
        let start = std::time::Instant::now();
        let err = d.output("hello").await.unwrap_err();
        assert!(matches!(err, OutputError::NoTextField), "got {err:?}");
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "timeout took too long: {:?}",
            start.elapsed()
        );
    }

    #[tokio::test]
    async fn timeout_on_later_chunk_maps_to_injection_failed() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("seen-first");
        let script = dir.path().join("wl-ime-type");
        crate::test_support::write_script(
            &script,
            &format!(
                "#!/bin/sh\n\
                 if [ -f '{m}' ]; then exec sleep 30; fi\n\
                 : > '{m}'\n\
                 exit 0\n",
                m = marker.display()
            ),
        );

        let d = driver(false, None, 100)
            .with_program(&script)
            .with_max_chunk_bytes(5);
        let err = d.output("hello world").await.unwrap_err();
        assert!(
            matches!(err, OutputError::InjectionFailed(ref msg) if msg.contains("chunk 2/")),
            "got {err:?}"
        );
    }

    #[tokio::test]
    async fn nonzero_exit_fails_with_stderr_for_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let (prog, _, _) = fake_wl_ime_type(
            dir.path(),
            "echo 'IME is unavailable (maybe another IME is active?)' >&2; exit 1",
        );
        let d = driver(false, None, 2000).with_program(&prog);
        let err = d.output("hello").await.unwrap_err();
        match err {
            OutputError::InjectionFailed(msg) => {
                assert!(msg.contains("IME is unavailable"), "{msg}");
            }
            other => panic!("expected InjectionFailed, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn missing_binary_reports_not_found() {
        let d = driver(false, None, 2000).with_program("/nonexistent/wl-ime-type");
        assert!(!d.program_exists());
        assert!(matches!(
            d.output("hello").await,
            Err(OutputError::WlImeTypeNotFound)
        ));
    }

    #[tokio::test]
    async fn empty_text_never_runs_wl_ime_type() {
        let dir = tempfile::tempdir().unwrap();
        let (prog, calls_log, _) = fake_wl_ime_type(dir.path(), "exit 0");
        let d = driver(true, None, 2000).with_program(&prog);
        d.output("").await.unwrap();
        assert!(!calls_log.exists());
    }
}
