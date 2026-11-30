//! dotool-based text output
//!
//! Uses dotool to simulate keyboard input with keyboard-layout-aware key lookup.
//! Unlike ydotool, direct `dotool` invocations can respect keyboard layouts
//! and variants via XKB environment variables when converting text to key
//! events.
//!
//! ## Fast path: dotoold + dotoolc
//!
//! dotool ships a daemon/client pair specifically for low-latency repeated
//! typing. When `dotoold` is running and the current output does not need a
//! per-call XKB hint, voxtype detects its FIFO and routes output() through
//! `dotoolc` — which simply relays commands to the long-lived daemon. The
//! ~700ms uinput device setup is paid once at daemon startup, not on every
//! typed segment. Sub-10ms per call.
//!
//! Strongly recommended for streaming backends (Parakeet, Soniox), where
//! 60+ output() calls land per session — without the daemon, the first
//! call alone stalls for nearly a second. Voxtype's Arch package
//! installs `dotoold` as a dependency; setup is out of scope here.
//!
//! Keyboard layout (`DOTOOL_XKB_LAYOUT`) applies to **the daemon, not the
//! client**. For a fixed layout on the fast path, set the env var on dotoold's
//! startup and leave voxtype's dotool XKB fields unset. `dotoolc` does not
//! work with variants and cannot receive voxtype's per-call XKB hints, so when
//! voxtype has an XKB layout or variant hint it bypasses `dotoolc` and invokes
//! direct `dotool` so dotool uses the requested keymap for text-to-key lookup.
//!
//! Important: dotool still sends key events. It does not switch the active
//! desktop/compositor layout. The user must switch to the layout/variant they
//! want to type in before dictation.
//!
//! ## Fallback path: direct dotool
//!
//! When `dotoold` isn't running, voxtype spawns `dotool` directly per
//! call. This is correct but pays the full uinput init cost (~700ms) on
//! every typed segment — fine for one-shot batch transcription, painful
//! for streaming.
//! This is also the path used when voxtype needs an XKB layout or variant
//! hint, because direct `dotool` can receive those hints per invocation.
//!
//! ## Requirements
//!
//! - dotool installed (https://sr.ht/~geb/dotool/)
//! - Write access to /dev/uinput, preferably through a dedicated `uinput`
//!   group rather than `input`, which would also expose every keystroke
//!   (docs/USER_MANUAL.md, "Giving dotool and ydotool access to uinput")
//! - DOTOOL_XKB_LAYOUT set (on dotoold for the fixed-layout fast path, or in
//!   voxtype config for direct dotool fallback) for non-US keyboard layouts,
//!   with the matching desktop layout active

use super::TextOutput;
use crate::error::OutputError;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

static SLOW_PATH_WARNING_EMITTED: OnceLock<()> = OnceLock::new();

#[derive(Debug, Clone, PartialEq, Eq)]
struct DotoolInvocation {
    binary: &'static str,
    pipe: Option<PathBuf>,
    set_layout_env: bool,
    skipped_daemon_for_layout: bool,
}

/// Truncate a string for log emission, replacing newlines with literal `\n`
/// so multi-line dotool command streams stay on one log line. Keeps the
/// first `max_chars` Unicode scalars and appends an ellipsis when cut.
fn truncate_for_log(s: &str, max_chars: usize) -> String {
    let one_line = s.replace('\n', "\\n");
    if one_line.chars().count() <= max_chars {
        return one_line;
    }
    let head: String = one_line.chars().take(max_chars).collect();
    format!("{}…", head)
}

/// dotool-based text output with keyboard layout support.
pub struct DotoolOutput {
    /// Delay between keypresses in milliseconds
    type_delay_ms: u32,
    /// Delay before typing starts in milliseconds
    pre_type_delay_ms: u32,
    /// Whether to send Enter key after output
    auto_submit: bool,
    /// Text to append after transcription (before auto_submit)
    append_text: Option<String>,
    /// Keyboard layout (e.g., "de" for German, "fr" for French)
    xkb_layout: Option<String>,
    /// Keyboard layout variant (e.g., "nodeadkeys")
    xkb_variant: Option<String>,
    /// Send Shift+Enter rather than Enter for embedded newlines. Chat clients
    /// generally treat a bare Enter as "send".
    shift_enter_newlines: bool,
}

impl DotoolOutput {
    /// Create a new dotool output
    pub fn new(
        type_delay_ms: u32,
        pre_type_delay_ms: u32,
        auto_submit: bool,
        append_text: Option<String>,
        xkb_layout: Option<String>,
        xkb_variant: Option<String>,
        shift_enter_newlines: bool,
    ) -> Self {
        if let Some(ref layout) = xkb_layout {
            tracing::debug!("dotool: using keyboard layout '{}'", layout);
        }
        Self::maybe_warn_slow_path(xkb_layout.as_deref(), xkb_variant.as_deref());
        Self {
            type_delay_ms,
            pre_type_delay_ms,
            auto_submit,
            append_text,
            xkb_layout,
            xkb_variant,
            shift_enter_newlines,
        }
    }

    /// Public wrapper for the FIFO-detection helper so backspace paths
    /// (in `output/streaming.rs`) can decide whether to use `dotoolc` too.
    pub fn live_daemon_pipe_path() -> Option<PathBuf> {
        Self::daemon_pipe_path()
    }

    /// Detect whether `dotoold` is actually running and accepting input.
    /// Returns the FIFO path only when it exists, is a FIFO, AND opening
    /// it `O_WRONLY | O_NONBLOCK` succeeds — i.e. some process is reading
    /// the other end. A crashed daemon leaves the FIFO on disk; the
    /// kernel returns ENXIO from a non-blocking write-open in that case,
    /// so we cleanly fall back to direct `dotool`.
    fn daemon_pipe_path() -> Option<PathBuf> {
        use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
        let path = std::env::var("DOTOOL_PIPE")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/tmp/dotool-pipe"));
        let meta = std::fs::symlink_metadata(&path).ok()?;
        let expected_uid = unsafe { libc::geteuid() };
        if !meta.file_type().is_fifo() || (meta.uid() != expected_uid && meta.uid() != 0) {
            tracing::warn!(
                "Ignoring untrusted dotool FIFO {} (uid {}, mode {:o})",
                path.display(),
                meta.uid(),
                meta.mode()
            );
            return None;
        }

        let pipe = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&path)
            .ok()?;
        let opened = pipe.metadata().ok()?;
        if !opened.file_type().is_fifo()
            || (opened.uid() != expected_uid && opened.uid() != 0)
            || opened.dev() != meta.dev()
            || opened.ino() != meta.ino()
        {
            tracing::warn!("Dotool FIFO changed while it was being validated");
            return None;
        }
        Some(path)
    }

    /// Emit a visible configuration warning when XKB overrides force the slow direct-dotool path.
    fn maybe_warn_slow_path(xkb_layout: Option<&str>, xkb_variant: Option<&str>) {
        if SLOW_PATH_WARNING_EMITTED.get().is_some() {
            return;
        }

        if (xkb_layout.is_some() || xkb_variant.is_some()) && Self::daemon_pipe_path().is_some() {
            let _ = SLOW_PATH_WARNING_EMITTED.get_or_init(|| {
                if xkb_variant.is_some() {
                    tracing::warn!(
                        "dotool configuration warning: XKB variant override detected while dotoold is running; dotoolc cannot receive per-call layout/variant hints, so voxtype will use direct dotool (~750ms vs ~3ms per output). If a fixed layout without variants is enough, configure DOTOOL_XKB_LAYOUT on dotoold and remove voxtype's dotool XKB override; otherwise this slowdown is expected."
                    );
                } else {
                    tracing::warn!(
                        "dotool configuration warning: XKB layout override detected while dotoold is running; voxtype will use direct dotool (~750ms vs ~3ms per output). For the fast path, move DOTOOL_XKB_LAYOUT to dotoold's service environment and remove voxtype's dotool XKB layout override."
                    );
                }
            });
        }
    }

    fn build_commands(&self, text: &str) -> String {
        let mut commands = String::new();

        // Set delays if configured
        if self.type_delay_ms > 0 {
            commands.push_str(&format!("typedelay {}\n", self.type_delay_ms));
            commands.push_str(&format!("typehold {}\n", self.type_delay_ms));
        }

        let newline_key = if self.shift_enter_newlines {
            "key shift+enter\n"
        } else {
            "key enter\n"
        };
        Self::push_type_commands(&mut commands, text, newline_key);

        // Append text if configured (e.g., a space to separate sentences)
        if let Some(ref append) = self.append_text {
            Self::push_type_commands(&mut commands, append, newline_key);
        }

        // Send Enter key if auto_submit is enabled
        if self.auto_submit {
            commands.push_str("key enter\n");
        }

        commands
    }

    /// Frame text for dotool's line-oriented command protocol.
    ///
    /// Every user-controlled line receives its own `type` prefix. Without
    /// that framing, a newline followed by `key ...` or another dotool verb
    /// becomes a command rather than text. Treat CRLF and lone CR as newlines
    /// too: remote engines and replacement rules can produce either form.
    fn push_type_commands(commands: &mut String, text: &str, newline_key: &str) {
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        let mut lines = normalized.split('\n').peekable();
        while let Some(line) = lines.next() {
            // A blank line still needs its keypress, but `type ` with nothing
            // after it is not a useful command.
            if !line.is_empty() {
                commands.push_str("type ");
                commands.push_str(line);
                commands.push('\n');
            }
            if lines.peek().is_some() {
                commands.push_str(newline_key);
            }
        }
    }

    fn has_xkb_override(&self) -> bool {
        self.xkb_layout.is_some() || self.xkb_variant.is_some()
    }

    fn choose_invocation(&self, daemon_pipe: Option<PathBuf>) -> DotoolInvocation {
        if self.has_xkb_override() {
            return DotoolInvocation {
                binary: "dotool",
                pipe: None,
                set_layout_env: true,
                skipped_daemon_for_layout: daemon_pipe.is_some(),
            };
        }

        match daemon_pipe {
            Some(pipe) => DotoolInvocation {
                binary: "dotoolc",
                pipe: Some(pipe),
                set_layout_env: false,
                skipped_daemon_for_layout: false,
            },
            None => DotoolInvocation {
                binary: "dotool",
                pipe: None,
                set_layout_env: true,
                skipped_daemon_for_layout: false,
            },
        }
    }
}

#[async_trait::async_trait]
impl TextOutput for DotoolOutput {
    async fn output(&self, text: &str) -> Result<(), OutputError> {
        if text.is_empty() {
            return Ok(());
        }

        // Pre-typing delay if configured
        if self.pre_type_delay_ms > 0 {
            tracing::debug!(
                "dotool: sleeping {}ms before typing",
                self.pre_type_delay_ms
            );
            tokio::time::sleep(Duration::from_millis(self.pre_type_delay_ms as u64)).await;
        }

        let commands = self.build_commands(text);
        let invocation = self.choose_invocation(Self::daemon_pipe_path());
        if invocation.skipped_daemon_for_layout {
            tracing::debug!(
                "dotool: using direct dotool instead of dotoolc so the XKB layout/variant hint is honored"
            );
        }
        // Wire trace only at the TRACE level so the user's typed text
        // isn't dumped to logs on the default -vv (DEBUG) verbosity.
        // The dotool command stream contains every typed character.
        if tracing::enabled!(target: "voxtype::dotool::wire", tracing::Level::TRACE) {
            tracing::trace!(
                target: "voxtype::dotool::wire",
                "-> {:?}",
                truncate_for_log(&commands, 40)
            );
        }

        let mut cmd = Command::new(invocation.binary);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        if let Some(ref pipe) = invocation.pipe {
            cmd.env("DOTOOL_PIPE", pipe);
        }
        if invocation.set_layout_env {
            if let Some(ref layout) = self.xkb_layout {
                cmd.env("DOTOOL_XKB_LAYOUT", layout);
                cmd.env("XKB_DEFAULT_LAYOUT", layout);
            }
            if let Some(ref variant) = self.xkb_variant {
                cmd.env("DOTOOL_XKB_VARIANT", variant);
                cmd.env("XKB_DEFAULT_VARIANT", variant);
            }
        }

        let mut child = cmd.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                OutputError::DotoolNotFound
            } else {
                OutputError::InjectionFailed(format!(
                    "Failed to spawn {}: {}",
                    invocation.binary, e
                ))
            }
        })?;

        // Write commands to stdin
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(commands.as_bytes()).await.map_err(|e| {
                OutputError::InjectionFailed(format!(
                    "Failed to write to {} stdin: {}",
                    invocation.binary, e
                ))
            })?;
            // Close stdin to signal end of input
            drop(stdin);
        }

        // Wait for dotool to complete
        let output = child.wait_with_output().await.map_err(|e| {
            OutputError::InjectionFailed(format!("Failed to wait for {}: {}", invocation.binary, e))
        })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);

            // Check for common errors
            if stderr.contains("uinput") || stderr.contains("permission") {
                return Err(OutputError::InjectionFailed(format!(
                    "{}: no write access to /dev/uinput. Grant it with a dedicated uinput \
                     group (docs/USER_MANUAL.md, \"Giving dotool and ydotool access to uinput\").",
                    invocation.binary
                )));
            }
            return Err(OutputError::InjectionFailed(format!(
                "{} exited with error: {}",
                invocation.binary, stderr
            )));
        }

        tracing::info!(
            "Text typed via {} ({} chars)",
            invocation.binary,
            text.chars().count()
        );
        Ok(())
    }

    async fn is_available(&self) -> bool {
        // Check if dotool exists in PATH
        Command::new("which")
            .arg("dotool")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .map(|s| s.success())
            .unwrap_or(false)
    }

    fn name(&self) -> &'static str {
        "dotool"
    }
}

#[cfg(test)]
mod tests {

    fn driver(shift_enter: bool) -> DotoolOutput {
        DotoolOutput::new(0, 0, false, None, None, None, shift_enter)
    }

    /// #530: dotool's protocol is line-based, so a newline inside the text
    /// terminated the type command and everything after it was parsed as
    /// further commands and dropped. Spoken "new line" punctuation made this
    /// a routine failure, not an edge case.
    #[test]
    fn newlines_become_separate_type_commands() {
        let cmds = driver(false).build_commands("Test 1\nTest 2\nTest 3");
        assert_eq!(
            cmds,
            "type Test 1\nkey enter\ntype Test 2\nkey enter\ntype Test 3\n"
        );
    }

    /// Chat clients treat a bare Enter as send, which is what
    /// shift_enter_newlines exists for. dotool never received the setting.
    #[test]
    fn shift_enter_is_used_when_configured() {
        let cmds = driver(true).build_commands("one\ntwo");
        assert_eq!(cmds, "type one\nkey shift+enter\ntype two\n");
    }

    /// A blank line still needs its keypress, but an empty type command is
    /// not a useful thing to send.
    #[test]
    fn blank_lines_emit_the_keypress_without_an_empty_type() {
        let cmds = driver(false).build_commands("a\n\nb");
        assert_eq!(cmds, "type a\nkey enter\nkey enter\ntype b\n");
    }

    /// The overwhelmingly common case must be unchanged.
    #[test]
    fn single_line_text_is_one_type_command() {
        assert_eq!(driver(false).build_commands("hello"), "type hello\n");
    }
    use super::*;

    #[test]
    fn test_new() {
        let output = DotoolOutput::new(10, 0, false, None, Some("de".to_string()), None, false);
        assert_eq!(output.type_delay_ms, 10);
        assert_eq!(output.pre_type_delay_ms, 0);
        assert!(!output.auto_submit);
        assert_eq!(output.xkb_layout, Some("de".to_string()));
    }

    #[test]
    fn build_commands_basic() {
        let output = DotoolOutput::new(0, 0, false, None, None, None, false);
        let cmds = output.build_commands("Hello world");
        assert_eq!(cmds, "type Hello world\n");
    }

    #[test]
    fn build_commands_with_delay() {
        let output = DotoolOutput::new(17, 0, false, None, None, None, false);
        let cmds = output.build_commands("Test");
        assert!(cmds.contains("typedelay 17"));
        assert!(cmds.contains("typehold 17"));
        assert!(cmds.contains("type Test"));
    }

    #[test]
    fn build_commands_auto_submit_appends_enter() {
        let output = DotoolOutput::new(0, 0, true, None, None, None, false);
        let cmds = output.build_commands("hi");
        assert!(cmds.contains("key enter"));
    }

    #[test]
    fn build_commands_appends_text_before_enter() {
        let output = DotoolOutput::new(0, 0, true, Some(".".to_string()), None, None, false);
        let cmds = output.build_commands("hi");
        let dot_pos = cmds.find("type .\n").unwrap();
        let enter_pos = cmds.find("key enter\n").unwrap();
        assert!(dot_pos < enter_pos);
    }

    #[test]
    fn transcription_lines_cannot_inject_dotool_commands() {
        let output = DotoolOutput::new(0, 0, false, None, None, None, false);
        let cmds = output.build_commands("hello\nkey ctrl+alt+t\r\ntype payload\rkey enter");

        assert_eq!(
            cmds,
            concat!(
                "type hello\n",
                "key enter\n",
                "type key ctrl+alt+t\n",
                "key enter\n",
                "type type payload\n",
                "key enter\n",
                "type key enter\n",
            )
        );
    }

    #[test]
    fn appended_text_cannot_inject_dotool_commands() {
        let output = DotoolOutput::new(
            0,
            0,
            false,
            Some(".\nkey ctrl+alt+t".to_string()),
            None,
            None,
            true,
        );

        assert_eq!(
            output.build_commands("hi"),
            "type hi\ntype .\nkey shift+enter\ntype key ctrl+alt+t\n"
        );
    }

    #[test]
    fn choose_invocation_uses_dotoolc_when_daemon_available_without_xkb_override() {
        let output = DotoolOutput::new(0, 0, false, None, None, None, false);
        let invocation = output.choose_invocation(Some(PathBuf::from("/tmp/dotool-pipe")));

        assert_eq!(invocation.binary, "dotoolc");
        assert_eq!(invocation.pipe, Some(PathBuf::from("/tmp/dotool-pipe")));
        assert!(!invocation.set_layout_env);
        assert!(!invocation.skipped_daemon_for_layout);
    }

    #[test]
    fn choose_invocation_bypasses_daemon_when_layout_override_is_set() {
        let output = DotoolOutput::new(0, 0, false, None, Some("ru".to_string()), None, false);
        let invocation = output.choose_invocation(Some(PathBuf::from("/tmp/dotool-pipe")));

        assert_eq!(invocation.binary, "dotool");
        assert_eq!(invocation.pipe, None);
        assert!(invocation.set_layout_env);
        assert!(invocation.skipped_daemon_for_layout);
    }

    #[test]
    fn choose_invocation_bypasses_daemon_when_variant_override_is_set() {
        let output =
            DotoolOutput::new(0, 0, false, None, None, Some("phonetic".to_string()), false);
        let invocation = output.choose_invocation(Some(PathBuf::from("/tmp/dotool-pipe")));

        assert_eq!(invocation.binary, "dotool");
        assert_eq!(invocation.pipe, None);
        assert!(invocation.set_layout_env);
        assert!(invocation.skipped_daemon_for_layout);
    }

    /// Serialize tests that mutate `DOTOOL_PIPE` — Rust's default
    /// parallel test runner would otherwise see one test's env change
    /// from another. RAII guard restores the prior value on drop so a
    /// panicking test doesn't pollute the rest of the run.
    static DOTOOL_PIPE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    struct DotoolPipeEnvGuard {
        prior: Option<String>,
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    impl DotoolPipeEnvGuard {
        fn set(value: &str) -> Self {
            // Allow re-entry on a poisoned lock; one panicking test
            // shouldn't break every subsequent test in the same file.
            let lock = DOTOOL_PIPE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let prior = std::env::var("DOTOOL_PIPE").ok();
            std::env::set_var("DOTOOL_PIPE", value);
            Self { prior, _lock: lock }
        }
    }

    impl Drop for DotoolPipeEnvGuard {
        fn drop(&mut self) {
            match self.prior.take() {
                Some(v) => std::env::set_var("DOTOOL_PIPE", v),
                None => std::env::remove_var("DOTOOL_PIPE"),
            }
        }
    }

    #[test]
    fn daemon_pipe_detection_respects_env_var() {
        let _guard = DotoolPipeEnvGuard::set("/nonexistent/dotool-pipe-test");
        assert!(DotoolOutput::daemon_pipe_path().is_none());
    }

    #[test]
    fn daemon_pipe_detection_accepts_an_owned_fifo_with_a_reader() {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::OpenOptionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dotool-pipe");
        let c_path = CString::new(path.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
        let _reader = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)
            .unwrap();
        let _guard = DotoolPipeEnvGuard::set(path.to_str().unwrap());

        assert_eq!(DotoolOutput::daemon_pipe_path(), Some(path));
    }

    #[test]
    fn daemon_pipe_detection_rejects_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        let path = dir.path().join("dotool-pipe");
        std::fs::write(&target, "not a pipe").unwrap();
        std::os::unix::fs::symlink(target, &path).unwrap();
        let _guard = DotoolPipeEnvGuard::set(path.to_str().unwrap());

        assert!(DotoolOutput::daemon_pipe_path().is_none());
    }

    #[test]
    fn maybe_warn_slow_path_does_not_panic() {
        let _guard = DotoolPipeEnvGuard::set("/nonexistent/dotool-pipe-test");
        DotoolOutput::maybe_warn_slow_path(None, None);
        DotoolOutput::maybe_warn_slow_path(Some("us"), None);
    }
}
