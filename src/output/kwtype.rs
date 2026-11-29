//! kwtype-based text output for KDE Plasma on Wayland
//!
//! KWin does not implement the virtual-keyboard protocol wtype needs. kwtype
//! (https://github.com/Sporif/KWtype) types through KWin's own Fake Input
//! protocol instead, and handles layouts and characters outside the current
//! layout (umlauts, accents) itself.
//!
//! Requirements:
//! - kwtype installed, with the `kwtype.desktop` file its install ships:
//!   KWin only grants Fake Input to programs whose desktop file lists
//!   `X-KDE-Wayland-Interfaces=org_kde_kwin_fake_input`
//! - A KDE Plasma Wayland session
//!
//! Opt-in only: it is never in the default chain. A user picks it with
//! `driver_order = ["kwtype", ...]`.

use super::TextOutput;
use crate::error::OutputError;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

/// kwtype-based text output.
pub struct KwtypeOutput {
    /// The kwtype executable: `kwtype` from PATH, or a fake in tests
    program: PathBuf,
    /// Delay between keypresses in milliseconds
    type_delay_ms: u32,
    /// Delay before typing starts in milliseconds
    pre_type_delay_ms: u32,
    /// Whether to press Enter after output
    auto_submit: bool,
    /// Text to append after transcription (before auto_submit)
    append_text: Option<String>,
    /// Whether embedded newlines must be typed as Shift+Enter rather than Return.
    /// kwtype cannot send Shift+Enter, so when enabled and the payload contains a
    /// line break we skip kwtype so the fallback chain can deliver it safely.
    shift_enter_newlines: bool,
}

impl KwtypeOutput {
    /// Create a new kwtype output
    pub fn new(
        type_delay_ms: u32,
        pre_type_delay_ms: u32,
        auto_submit: bool,
        append_text: Option<String>,
        shift_enter_newlines: bool,
    ) -> Self {
        Self {
            program: PathBuf::from("kwtype"),
            type_delay_ms,
            pre_type_delay_ms,
            auto_submit,
            append_text,
            shift_enter_newlines,
        }
    }

    /// Use `program` instead of `kwtype` from PATH. Tests point this at a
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

    /// The text kwtype is given: the transcription, the appended text and
    /// the auto-submit Enter.
    ///
    /// kwtype maps each character through `xkb_utf32_to_keysym`, which
    /// turns "\n" into the Linefeed keysym rather than Return, so newlines
    /// and the auto-submit Enter are sent as "\r" (Return).
    fn text_to_type(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len() + 2);
        out.push_str(text);
        if let Some(append) = &self.append_text {
            out.push_str(append);
        }
        let mut out = out.replace("\r\n", "\r").replace('\n', "\r");
        if self.auto_submit {
            out.push('\r');
        }
        out
    }

    /// kwtype's arguments for `text`. kwtype types its positional
    /// arguments back to back with no separator, so the text goes in as one
    /// argument. `--` keeps text that starts with a dash from being read as
    /// an option.
    fn args(&self, text: &str) -> Vec<String> {
        let mut args = Vec::new();
        if self.type_delay_ms > 0 {
            args.push("--key-delay".to_string());
            args.push(self.type_delay_ms.to_string());
        }
        args.push("--".to_string());
        args.push(text.to_string());
        args
    }
}

/// Whether `XDG_CURRENT_DESKTOP` names KDE (it is a colon-separated list).
fn is_kde_desktop(current_desktop: Option<&str>) -> bool {
    current_desktop.is_some_and(|desktop| {
        desktop
            .split(':')
            .any(|component| component.eq_ignore_ascii_case("kde"))
    })
}

/// Whether this is a KDE Plasma Wayland session, the only place kwtype works.
pub fn is_kde_wayland() -> bool {
    is_kde_desktop(std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref())
        && super::session::detect() == super::session::DisplaySession::Wayland
}

#[async_trait::async_trait]
impl TextOutput for KwtypeOutput {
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
                "kwtype does not support Shift+Enter for embedded newlines".to_string(),
            ));
        }

        if self.pre_type_delay_ms > 0 {
            tracing::debug!(
                "kwtype: sleeping {}ms before typing",
                self.pre_type_delay_ms
            );
            tokio::time::sleep(Duration::from_millis(self.pre_type_delay_ms as u64)).await;
        }

        let typed = self.text_to_type(text);
        tracing::debug!(
            "Running: kwtype --key-delay {} ({} chars)",
            self.type_delay_ms,
            typed.chars().count()
        );

        let output = Command::new(&self.program)
            .args(self.args(&typed))
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .await
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    OutputError::KwtypeNotFound
                } else {
                    OutputError::InjectionFailed(e.to_string())
                }
            })?;

        // Exit 2 means some characters could not be typed and the rest
        // were; anything else non-zero means nothing was typed (no KWin,
        // or Fake Input was refused), so the next driver should try.
        match output.status.code() {
            Some(0) => {}
            Some(2) => {
                let stderr = String::from_utf8_lossy(&output.stderr);
                tracing::warn!("kwtype could not type some characters: {}", stderr.trim());
            }
            _ => {
                let stderr = String::from_utf8_lossy(&output.stderr);
                return Err(OutputError::InjectionFailed(format!(
                    "kwtype failed: {}",
                    stderr.trim()
                )));
            }
        }

        tracing::info!("Text typed via kwtype ({} chars)", text.chars().count());
        Ok(())
    }

    async fn is_available(&self) -> bool {
        is_kde_wayland() && self.program_exists()
    }

    fn name(&self) -> &'static str {
        "kwtype"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(auto_submit: bool, append: Option<&str>) -> KwtypeOutput {
        KwtypeOutput::new(0, 0, auto_submit, append.map(str::to_string), false)
    }

    #[test]
    fn newlines_and_auto_submit_are_sent_as_return() {
        let o = output(false, None);
        assert_eq!(o.text_to_type("one\ntwo\r\nthree"), "one\rtwo\rthree");
        let o = output(true, Some(" "));
        assert_eq!(o.text_to_type("hello"), "hello \r");
    }

    #[test]
    fn text_is_passed_after_the_end_of_options() {
        let o = output(false, None);
        assert_eq!(o.args("-v"), ["--", "-v"]);
        let o = KwtypeOutput::new(12, 0, false, None, false);
        assert_eq!(o.args("hi"), ["--key-delay", "12", "--", "hi"]);
    }

    #[test]
    fn kde_is_detected_in_a_desktop_list() {
        assert!(is_kde_desktop(Some("KDE")));
        assert!(is_kde_desktop(Some("foo:kde")));
        assert!(!is_kde_desktop(Some("GNOME")));
        assert!(!is_kde_desktop(Some("Hyprland")));
        assert!(!is_kde_desktop(None));
    }

    #[test]
    fn umlauts_pass_through_unchanged() {
        assert_eq!(output(false, None).text_to_type("Grüße"), "Grüße");
    }

    /// A fake kwtype that logs its argument count and each argument (one
    /// per line) to `calls.log`, then runs `body`.
    fn fake_kwtype(dir: &std::path::Path, body: &str) -> (PathBuf, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let log = dir.join("calls.log");
        let script = dir.join("kwtype");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"argc=$#\" >> '{log}'\nfor a in \"$@\"; do printf '%s\\n' \"$a\" >> '{log}'; done\n{body}\n",
                log = log.display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        (script, log)
    }

    fn calls(log: &std::path::Path) -> String {
        std::fs::read_to_string(log).unwrap_or_default()
    }

    #[tokio::test]
    async fn text_goes_to_kwtype_as_one_argument() {
        let dir = tempfile::tempdir().unwrap();
        let (prog, log) = fake_kwtype(dir.path(), "exit 0");
        let o = KwtypeOutput::new(5, 0, true, None, false).with_program(&prog);
        o.output("hello there").await.unwrap();
        assert_eq!(calls(&log), "argc=4\n--key-delay\n5\n--\nhello there\r\n");
    }

    #[tokio::test]
    async fn shift_enter_newlines_skips_kwtype_for_embedded_newlines() {
        let dir = tempfile::tempdir().unwrap();
        let (prog, log) = fake_kwtype(dir.path(), "exit 0");
        let o = KwtypeOutput::new(0, 0, false, None, true).with_program(&prog);
        let err = o.output("first line\nsecond line").await.unwrap_err();
        assert!(
            matches!(err, OutputError::InjectionFailed(ref msg) if msg.contains("Shift+Enter")),
            "got {err:?}"
        );
        // Must skip before spawning kwtype so nothing is partially typed.
        assert_eq!(calls(&log), "");
        // Single-line text still types normally with shift_enter_newlines enabled.
        o.output("single line").await.unwrap();
        assert_eq!(calls(&log), "argc=2\n--\nsingle line\n");
    }

    #[tokio::test]
    async fn exit_2_is_partial_output_not_a_failure() {
        // kwtype exits 2 when it could not convert some characters but
        // typed the rest. Falling through would type the text twice.
        let dir = tempfile::tempdir().unwrap();
        let (prog, _log) = fake_kwtype(
            dir.path(),
            "echo \"Failed to convert character '0x1' to keysym\" >&2; exit 2",
        );
        let o = output(false, None).with_program(&prog);
        assert!(o.output("hi").await.is_ok());
    }

    #[tokio::test]
    async fn exit_1_fails_so_the_next_driver_runs() {
        let dir = tempfile::tempdir().unwrap();
        let (prog, _log) = fake_kwtype(
            dir.path(),
            "echo 'Failed to authenticate fake input protoccol within timeout' >&2; exit 1",
        );
        let o = output(false, None).with_program(&prog);
        match o.output("hi").await {
            Err(OutputError::InjectionFailed(msg)) => {
                assert!(msg.contains("Failed to authenticate fake input"), "{msg}")
            }
            other => panic!("expected InjectionFailed, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_missing_program_reports_not_found() {
        let o = output(false, None).with_program("/nonexistent/kwtype");
        assert!(!o.program_exists());
        assert!(matches!(
            o.output("hi").await,
            Err(OutputError::KwtypeNotFound)
        ));
    }

    #[tokio::test]
    async fn empty_text_never_runs_kwtype() {
        let dir = tempfile::tempdir().unwrap();
        let (prog, log) = fake_kwtype(dir.path(), "exit 0");
        let o = output(true, None).with_program(&prog);
        o.output("").await.unwrap();
        assert_eq!(calls(&log), "");
    }
}
