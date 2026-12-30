//! kwin-type-based text output for KDE Plasma on Wayland
//!
//! KWin does not implement the virtual-keyboard protocol wtype needs.
//! kwin-type (https://git.zx2c4.com/kwin-type/) types UTF-8 text read from
//! stdin directly through KWin's Fake Input and Keystate protocols (KWin >= 6.8),
//! without needing /dev/uinput or XDG RemoteDesktop portals.
//!
//! Requirements:
//! - `kwin-type` installed on PATH
//! - A KDE Plasma Wayland session (KWin >= 6.8)
//!
//! Opt-in only: it is never in the default chain. A user picks it with
//! `driver_order = ["kwin-type", ...]`.

use super::TextOutput;
use crate::error::OutputError;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

/// kwin-type-based text output.
pub struct KwinTypeOutput {
    /// The kwin-type executable: `kwin-type` from PATH, or a fake in tests
    program: PathBuf,
    /// Delay before typing starts in milliseconds
    pre_type_delay_ms: u32,
    /// Whether to press Enter after output
    auto_submit: bool,
    /// Text to append after transcription (before auto_submit)
    append_text: Option<String>,
    /// Whether embedded newlines must be typed as Shift+Enter rather than Return.
    /// kwin-type only types UTF-8 text from stdin and cannot send Shift+Enter, so
    /// when enabled and the payload contains a line break we skip kwin-type so
    /// the fallback chain can deliver it safely.
    shift_enter_newlines: bool,
}

impl KwinTypeOutput {
    /// Create a new kwin-type output
    pub fn new(
        pre_type_delay_ms: u32,
        auto_submit: bool,
        append_text: Option<String>,
        shift_enter_newlines: bool,
    ) -> Self {
        Self {
            program: PathBuf::from("kwin-type"),
            pre_type_delay_ms,
            auto_submit,
            append_text,
            shift_enter_newlines,
        }
    }

    /// Use `program` instead of `kwin-type` from PATH. Tests point this at a
    /// fake so no key ever reaches a real session.
    #[cfg(test)]
    fn with_program(mut self, program: impl Into<PathBuf>) -> Self {
        self.program = program.into();
        self
    }

    fn program_exists(&self) -> bool {
        if self.program.components().count() > 1 {
            self.program.is_file()
        } else {
            which::which(&self.program).is_ok()
        }
    }

    /// The UTF-8 payload written to `kwin-type` stdin: the transcription, the
    /// appended text, and a trailing newline when `auto_submit` is enabled.
    fn text_to_type(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len() + 2);
        out.push_str(text);
        if let Some(append) = &self.append_text {
            out.push_str(append);
        }
        let mut out = out.replace("\r\n", "\n").replace('\r', "\n");
        if self.auto_submit {
            out.push('\n');
        }
        out
    }
}

#[async_trait::async_trait]
impl TextOutput for KwinTypeOutput {
    async fn output(&self, text: &str) -> Result<(), OutputError> {
        if text.is_empty() {
            return Ok(());
        }

        if self.shift_enter_newlines
            && (text.contains('\n')
                || text.contains('\r')
                || self
                    .append_text
                    .as_deref()
                    .is_some_and(|a| a.contains('\n') || a.contains('\r')))
        {
            return Err(OutputError::InjectionFailed(
                "kwin-type does not support Shift+Enter for embedded newlines".to_string(),
            ));
        }

        if self.pre_type_delay_ms > 0 {
            tracing::debug!(
                "kwin-type: sleeping {}ms before typing",
                self.pre_type_delay_ms
            );
            tokio::time::sleep(Duration::from_millis(self.pre_type_delay_ms as u64)).await;
        }

        let typed = self.text_to_type(text);
        tracing::debug!(
            "Running: kwin-type ({} chars via stdin)",
            typed.chars().count()
        );

        let mut child = Command::new(&self.program)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    OutputError::KwinTypeNotFound
                } else {
                    OutputError::InjectionFailed(e.to_string())
                }
            })?;

        if let Some(mut stdin) = child.stdin.take() {
            if let Err(e) = stdin.write_all(typed.as_bytes()).await {
                if e.kind() != std::io::ErrorKind::BrokenPipe {
                    return Err(OutputError::InjectionFailed(format!(
                        "failed writing to kwin-type stdin: {e}"
                    )));
                }
            }
            let _ = stdin.shutdown().await;
        }

        let output = child
            .wait_with_output()
            .await
            .map_err(|e| OutputError::InjectionFailed(e.to_string()))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(OutputError::InjectionFailed(format!(
                "kwin-type failed: {}",
                stderr.trim()
            )));
        }

        tracing::info!("Text typed via kwin-type ({} chars)", text.chars().count());
        Ok(())
    }

    async fn is_available(&self) -> bool {
        super::kwtype::is_kde_wayland() && self.program_exists()
    }

    fn name(&self) -> &'static str {
        "kwin-type"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(auto_submit: bool, append: Option<&str>) -> KwinTypeOutput {
        KwinTypeOutput::new(0, auto_submit, append.map(str::to_string), false)
    }

    #[test]
    fn newlines_and_auto_submit_normalize_to_lf() {
        let o = output(false, None);
        assert_eq!(o.text_to_type("one\ntwo\r\nthree"), "one\ntwo\nthree");
        let o = output(true, Some(" "));
        assert_eq!(o.text_to_type("hello"), "hello \n");
    }

    #[test]
    fn unicode_passes_through_unchanged() {
        assert_eq!(output(false, None).text_to_type("Grüße 🚀"), "Grüße 🚀");
    }

    /// A fake kwin-type that captures its stdin into `stdin.log`, then runs `body`.
    fn fake_kwin_type(dir: &std::path::Path, body: &str) -> (PathBuf, PathBuf) {
        let log = dir.join("stdin.log");
        let script = dir.join("kwin-type");
        let content = format!("#!/bin/sh\ncat > '{}'\n{}\n", log.display(), body);
        crate::test_support::write_script(&script, &content);
        (script, log)
    }

    #[tokio::test]
    async fn text_is_piped_to_kwin_type_stdin() {
        let dir = tempfile::tempdir().unwrap();
        let (prog, log) = fake_kwin_type(dir.path(), "exit 0");
        let o = KwinTypeOutput::new(0, true, Some(" ".to_string()), false).with_program(&prog);
        o.output("hello world").await.unwrap();
        let got = std::fs::read_to_string(&log).unwrap();
        assert_eq!(got, "hello world \n");
    }

    #[tokio::test]
    async fn shift_enter_newlines_skips_kwin_type_for_embedded_newlines() {
        let dir = tempfile::tempdir().unwrap();
        let (prog, log) = fake_kwin_type(dir.path(), "exit 0");
        let o = KwinTypeOutput::new(0, false, None, true).with_program(&prog);
        let err = o.output("line one\nline two").await.unwrap_err();
        assert!(matches!(err, OutputError::InjectionFailed(_)));
        assert!(!log.exists(), "kwin-type must not be spawned when skipping");
    }

    #[tokio::test]
    async fn nonzero_exit_fails_with_stderr() {
        let dir = tempfile::tempdir().unwrap();
        let (prog, _log) = fake_kwin_type(dir.path(), "echo 'fake input refused' >&2; exit 1");
        let o = output(false, None).with_program(&prog);
        let err = o.output("hello").await.unwrap_err();
        match err {
            OutputError::InjectionFailed(msg) => {
                assert!(msg.contains("fake input refused"), "{msg}")
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }

    #[tokio::test]
    async fn missing_binary_reports_not_found() {
        let o = output(false, None).with_program("/nonexistent/kwin-type");
        assert!(matches!(
            o.output("hello").await,
            Err(OutputError::KwinTypeNotFound)
        ));
    }

    #[tokio::test]
    async fn empty_text_never_runs_kwin_type() {
        let dir = tempfile::tempdir().unwrap();
        let (prog, log) = fake_kwin_type(dir.path(), "exit 0");
        let o = output(false, None).with_program(&prog);
        o.output("").await.unwrap();
        assert!(!log.exists());
    }
}
