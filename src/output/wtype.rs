//! wtype-based text output
//!
//! Uses wtype to simulate keyboard input on Wayland. This is the preferred
//! method on Wayland because:
//! - No daemon required (unlike ydotool)
//! - Better Unicode/CJK support
//!
//! Text is piped over stdin (`wtype -`) with `LC_ALL=C.UTF-8` rather than
//! passed on the command line so transcripts never appear in `/proc/<pid>/cmdline`
//! or `ps` (#1306). Auto-submit sends a literal `\n` over stdin rather than
//! `wtype -k Return`, which maps to physical Escape on Hyprland in `wtype 0.5`
//! (#1307).
//!
//! Requires:
//! - wtype installed
//! - Running on Wayland (WAYLAND_DISPLAY set)

use super::TextOutput;
use crate::error::OutputError;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

/// Maximum unique characters per `wtype` invocation for non-ASCII text (#695).
///
/// Upstream `wtype` (atx/wtype#71) builds a temporary XKB keymap by assigning
/// each unique character in one invocation to sequential evdev keycodes
/// starting at 1 (XKB keycode 9). Clients that inspect physical keycodes
/// instead of keysyms interpret keycode 14 (XKB 22) as BackSpace, 15 (XKB 23)
/// as Tab, and higher keycodes as Enter, modifiers, or function keys. Leaving
/// one slot for `Shift_L` when `shift_prefix` is enabled caps safe unique
/// characters per call at 12.
const WTYPE_MAX_UNIQUE_CHARS: usize = 12;

/// Upper bound on the Hyprland `hyprctl -j activewindow` XWayland check.
const HYPRCTL_XWAYLAND_TIMEOUT: Duration = Duration::from_millis(250);

/// Process-wide cache for whether `wtype` on `PATH` is v0.5 or newer.
static WTYPE_IS_V05_OR_NEWER: OnceLock<bool> = OnceLock::new();

/// Probe whether `program` is `wtype` v0.5 or newer.
///
/// `wtype` has no `--version` or `--help` flag. Between v0.4 and v0.5,
/// upstream added two commits: extra modifier names `mod1`..`mod4`
/// (`4b9cc29`) and printable-keycode mapping for literal-only invocations
/// (`82bca82`, `atx/wtype#71`). Because `parse_args()` validates `-M` names
/// before calling `wl_display_connect()`, running `wtype -M mod1` with
/// Wayland disconnected exits immediately without touching the compositor:
/// - `wtype < 0.5` prints `Invalid modifier name 'mod1'`
/// - `wtype >= 0.5` accepts `mod1` and prints `Wayland connection failed`
fn probe_wtype_is_v05_or_newer(program: impl AsRef<OsStr>) -> bool {
    std::process::Command::new(program)
        .args(["-M", "mod1"])
        .env("WAYLAND_DISPLAY", "/nonexistent/voxtype-wtype-probe")
        .env_remove("WAYLAND_SOCKET")
        .env_remove("XDG_RUNTIME_DIR")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map(|output| {
            let stderr = String::from_utf8_lossy(&output.stderr);
            stderr.contains("Wayland connection failed")
                && !stderr.contains("Invalid modifier name")
        })
        .unwrap_or(false)
}

/// Parse `hyprctl -j activewindow` output and return `true` when the focused
/// window is an XWayland client (`"xwayland": true`).
///
/// Returns `false` when no window is focused (`{}`), the field is absent, or
/// the output cannot be parsed, so unknown state never blocks typing.
fn hyprland_active_window_is_xwayland(json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|v| v.get("xwayland").and_then(serde_json::Value::as_bool))
        .unwrap_or(false)
}

/// Query `hyprctl -j activewindow` to detect focused XWayland windows on
/// Hyprland (`atx/wtype#62`). Non-fatal if `hyprctl` is absent, fails, or
/// times out.
async fn query_hyprland_xwayland(hyprctl: &Path) -> bool {
    let child = Command::new(hyprctl)
        .args(["-j", "activewindow"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();

    let output = match tokio::time::timeout(HYPRCTL_XWAYLAND_TIMEOUT, child).await {
        Ok(Ok(output)) if output.status.success() => output,
        Ok(Ok(output)) => {
            tracing::debug!(
                "hyprctl -j activewindow exited with {}; continuing with wtype",
                output.status
            );
            return false;
        }
        Ok(Err(e)) => {
            tracing::debug!(
                "Could not run {} -j activewindow ({}); continuing with wtype",
                hyprctl.display(),
                e
            );
            return false;
        }
        Err(_) => {
            tracing::debug!(
                "{} -j activewindow timed out after {:?}; continuing with wtype",
                hyprctl.display(),
                HYPRCTL_XWAYLAND_TIMEOUT
            );
            return false;
        }
    };

    let json = String::from_utf8_lossy(&output.stdout);
    hyprland_active_window_is_xwayland(&json)
}

/// How `WtypeOutput` checks whether the focused Hyprland window is XWayland.
enum HyprlandXwaylandCheck {
    /// Production default: query `hyprctl -j activewindow` only when
    /// `HYPRLAND_INSTANCE_SIGNATURE` is set.
    Auto,
    /// Test override: query the given `hyprctl` binary unconditionally, or
    /// skip the check when `None`.
    #[cfg(test)]
    Fixed(Option<PathBuf>),
}

/// Split non-ASCII text into slices whose unique character count stays within
/// `max_unique`, so `wtype`'s temporary keymap never reaches BackSpace/Tab or
/// modifier keycodes. Pure ASCII text is returned as a single slice.
fn chunk_for_wtype_keymap(text: &str, max_unique: usize) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    if text.is_ascii() || max_unique == 0 {
        return vec![text];
    }

    let mut chunks = Vec::new();
    let mut seen = HashSet::with_capacity(max_unique);
    let mut chunk_start = 0;

    for (idx, ch) in text.char_indices() {
        if !seen.contains(&ch) && seen.len() == max_unique {
            chunks.push(&text[chunk_start..idx]);
            chunk_start = idx;
            seen.clear();
        }
        seen.insert(ch);
    }

    if chunk_start < text.len() {
        chunks.push(&text[chunk_start..]);
    }
    chunks
}

/// wtype-based text output
pub struct WtypeOutput {
    /// The `wtype` executable (`wtype` from PATH, or a fake in tests)
    program: PathBuf,
    /// Whether to send Enter key after output
    auto_submit: bool,
    /// Text to append after transcription (before auto_submit)
    append_text: Option<String>,
    /// Delay between keystrokes in milliseconds
    type_delay_ms: u32,
    /// Delay before typing starts (ms), allows virtual keyboard to initialize
    pre_type_delay_ms: u32,
    /// Convert newlines to Shift+Enter (for apps where Enter submits)
    shift_enter_newlines: bool,
    /// Prefix output with Shift press/release (workaround for CJK first char drop on wtype < 0.5)
    shift_prefix: bool,
    /// Per-instance v0.5 probe cache used when `program` is overridden in tests
    v05_cache: OnceLock<bool>,
    /// Hyprland XWayland guard strategy
    xwayland_check: HyprlandXwaylandCheck,
}

impl WtypeOutput {
    /// Create a new wtype output
    pub fn new(
        auto_submit: bool,
        append_text: Option<String>,
        type_delay_ms: u32,
        pre_type_delay_ms: u32,
        shift_enter_newlines: bool,
        shift_prefix: bool,
    ) -> Self {
        Self {
            program: PathBuf::from("wtype"),
            auto_submit,
            append_text,
            type_delay_ms,
            pre_type_delay_ms,
            shift_enter_newlines,
            shift_prefix,
            v05_cache: OnceLock::new(),
            xwayland_check: HyprlandXwaylandCheck::Auto,
        }
    }

    /// Use `program` instead of `wtype` from PATH (for tests).
    #[cfg(test)]
    fn with_program(mut self, program: impl Into<PathBuf>) -> Self {
        self.program = program.into();
        self
    }

    /// Override the Hyprland XWayland check executable (or disable it with `None`) in tests.
    #[cfg(test)]
    fn with_hyprctl(mut self, hyprctl: Option<PathBuf>) -> Self {
        self.xwayland_check = HyprlandXwaylandCheck::Fixed(hyprctl);
        self
    }

    /// Whether `-P Shift_L -p Shift_L` should be passed to `wtype`.
    ///
    /// On `wtype >= 0.5`, passing `-P`/`-p` disables `literal_only` printable
    /// keycode mapping and re-triggers `atx/wtype#71` (stray F-keys and Enter
    /// even on plain ASCII), so `shift_prefix` is skipped (#1307).
    fn should_use_shift_prefix(&self) -> bool {
        if !self.shift_prefix {
            return false;
        }
        let is_v05 = if self.program == Path::new("wtype") {
            *WTYPE_IS_V05_OR_NEWER.get_or_init(|| probe_wtype_is_v05_or_newer(&self.program))
        } else {
            *self
                .v05_cache
                .get_or_init(|| probe_wtype_is_v05_or_newer(&self.program))
        };
        if is_v05 {
            tracing::debug!(
                "Skipping wtype_shift_prefix (-P Shift_L -p Shift_L): wtype >= 0.5 \
                 disables printable-keycode mapping when -P/-p is passed (#1307)"
            );
            return false;
        }
        true
    }

    async fn focused_window_is_xwayland(&self) -> bool {
        match &self.xwayland_check {
            HyprlandXwaylandCheck::Auto => {
                if !super::hyprland::session_detected() {
                    return false;
                }
                query_hyprland_xwayland(Path::new("hyprctl")).await
            }
            #[cfg(test)]
            HyprlandXwaylandCheck::Fixed(Some(program)) => query_hyprland_xwayland(program).await,
            #[cfg(test)]
            HyprlandXwaylandCheck::Fixed(None) => false,
        }
    }

    /// Type a string of text using wtype, chunking non-ASCII text to avoid
    /// wtype's temporary keymap overflowing into BackSpace/Tab/modifier
    /// keycodes (#695).
    async fn type_text(&self, text: &str) -> Result<(), OutputError> {
        for chunk in chunk_for_wtype_keymap(text, WTYPE_MAX_UNIQUE_CHARS) {
            self.type_text_chunk(chunk).await?;
        }
        Ok(())
    }

    /// Type a single chunk in one `wtype -` invocation by piping text over stdin.
    async fn type_text_chunk(&self, text: &str) -> Result<(), OutputError> {
        if text.is_empty() {
            return Ok(());
        }
        self.run_wtype_stdin(text, true).await
    }

    /// Pipe `text` to `wtype -` over stdin with `LC_ALL=C.UTF-8`.
    ///
    /// Piping over stdin keeps transcripts out of CLI `argv` (`/proc/<pid>/cmdline`,
    /// `ps`) and debug logs (#1306). Setting `LC_ALL=C.UTF-8` prevents `wtype`'s
    /// `mbstowcs()` stdin loop from silently truncating at the first non-ASCII
    /// UTF-8 byte when inherited locale variables are unset or `C`/`POSIX`.
    async fn run_wtype_stdin(
        &self,
        text: &str,
        with_typing_options: bool,
    ) -> Result<(), OutputError> {
        let mut cmd = Command::new(&self.program);
        cmd.kill_on_drop(true)
            .env("LC_ALL", "C.UTF-8")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        let mut debug_args = vec!["wtype".to_string()];

        if with_typing_options {
            // Add pre-typing delay if configured (helps prevent first character drop)
            if self.pre_type_delay_ms > 0 {
                cmd.arg("-s").arg(self.pre_type_delay_ms.to_string());
                debug_args.push(format!("-s {}", self.pre_type_delay_ms));
            }

            // Add inter-keystroke delay if configured
            if self.type_delay_ms > 0 {
                cmd.arg("-d").arg(self.type_delay_ms.to_string());
                debug_args.push(format!("-d {}", self.type_delay_ms));
            }

            // Add Shift prefix on legacy wtype (< 0.5) to prevent first CJK character
            // drop in some apps; skipped on wtype >= 0.5 (#1307).
            if self.should_use_shift_prefix() {
                cmd.arg("-P").arg("Shift_L").arg("-p").arg("Shift_L");
                debug_args.push("-P Shift_L -p Shift_L".to_string());
            }
        }

        cmd.arg("-");
        debug_args.push("-".to_string());

        tracing::debug!(
            chars = text.chars().count(),
            bytes = text.len(),
            "Running: {} (stdin)",
            debug_args.join(" ")
        );

        let mut child = cmd.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                OutputError::WtypeNotFound
            } else {
                OutputError::InjectionFailed(e.to_string())
            }
        })?;

        let mut write_err = None;
        if let Some(mut stdin) = child.stdin.take() {
            if let Err(e) = stdin.write_all(text.as_bytes()).await {
                write_err = Some(e);
            } else if let Err(e) = stdin.flush().await {
                write_err = Some(e);
            }
            drop(stdin);
        }

        let output = child
            .wait_with_output()
            .await
            .map_err(|e| OutputError::InjectionFailed(e.to_string()))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(OutputError::InjectionFailed(format!(
                "wtype failed: {}",
                stderr
            )));
        }

        if let Some(e) = write_err {
            return Err(OutputError::InjectionFailed(format!(
                "failed writing to wtype stdin: {}",
                e
            )));
        }

        Ok(())
    }

    /// Send Shift+Enter key combination using wtype
    async fn send_shift_enter(&self) -> Result<(), OutputError> {
        let output = Command::new(&self.program)
            .kill_on_drop(true)
            .env("LC_ALL", "C.UTF-8")
            .args(["-M", "shift", "-k", "Return", "-m", "shift"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .await
            .map_err(|e| {
                OutputError::InjectionFailed(format!("wtype Shift+Enter failed: {}", e))
            })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            tracing::warn!("Failed to send Shift+Enter: {}", stderr);
        }

        Ok(())
    }

    /// Send Enter key via literal `\n` over `wtype -` stdin.
    ///
    /// Using `wtype -k Return` sets `literal_only = false` in `wtype 0.5`,
    /// assigning `Return` to evdev keycode 1 (physical `Escape`) on Hyprland
    /// (#1307). Piping `\n` over stdin keeps `wtype` in `literal_only` mode so
    /// `Return` is sent on a printable evdev keycode.
    async fn send_enter(&self) -> Result<(), OutputError> {
        self.run_wtype_stdin("\n", false).await
    }

    /// Output text with newlines converted to Shift+Enter, appending any
    /// configured `append_text` and `auto_submit` Enter once at the end.
    async fn output_with_shift_enter_newlines(&self, text: &str) -> Result<(), OutputError> {
        let segments: Vec<&str> = text.split('\n').collect();
        let last = segments.len() - 1;

        for (i, segment) in segments.iter().enumerate() {
            if i == last {
                let mut tail = String::with_capacity(
                    segment.len()
                        + self.append_text.as_deref().map_or(0, str::len)
                        + usize::from(self.auto_submit),
                );
                tail.push_str(segment);
                if let Some(ref append) = self.append_text {
                    tail.push_str(append);
                }
                if !tail.is_empty() {
                    if self.auto_submit {
                        tail.push('\n');
                    }
                    self.type_text(&tail).await?;
                } else if self.auto_submit {
                    self.send_enter().await?;
                }
            } else {
                if !segment.is_empty() {
                    self.type_text(segment).await?;
                }
                self.send_shift_enter().await?;
            }
        }

        Ok(())
    }
}

#[async_trait::async_trait]
impl TextOutput for WtypeOutput {
    async fn output(&self, text: &str) -> Result<(), OutputError> {
        if text.is_empty() {
            return Ok(());
        }

        if self.focused_window_is_xwayland().await {
            tracing::debug!("Skipping wtype: focused Hyprland window is XWayland (atx/wtype#62)");
            return Err(OutputError::InjectionFailed(
                "focused window is an XWayland client; wtype cannot reliably type into \
                 XWayland windows (atx/wtype#62)"
                    .to_string(),
            ));
        }

        // If shift_enter_newlines is enabled, process text with Shift+Enter for newlines
        if self.shift_enter_newlines && text.contains('\n') {
            self.output_with_shift_enter_newlines(text).await?;
        } else {
            let mut payload = String::with_capacity(
                text.len()
                    + self.append_text.as_deref().map_or(0, str::len)
                    + usize::from(self.auto_submit),
            );
            payload.push_str(text);
            if let Some(ref append) = self.append_text {
                payload.push_str(append);
            }
            if self.auto_submit {
                payload.push('\n');
            }
            self.type_text(&payload).await?;
        }

        Ok(())
    }

    async fn is_available(&self) -> bool {
        // Just check if wtype exists in PATH
        // Don't check WAYLAND_DISPLAY - systemd services may not have it
        // wtype will fail naturally if Wayland isn't available
        if self.program.components().count() > 1 {
            self.program.is_file()
        } else {
            super::on_path(self.program.to_str().unwrap_or("wtype"))
        }
    }

    fn name(&self) -> &'static str {
        "wtype"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fake `wtype` script that records every invocation's argv, `LC_ALL`, and
    /// raw stdin bytes, and optionally simulates v0.4 vs v0.5 `-M mod1` probes.
    struct FakeWtype {
        program: PathBuf,
        args_log: PathBuf,
        env_log: PathBuf,
        stdin_log: PathBuf,
        probe_log: PathBuf,
    }

    fn make_fake_wtype(dir: &Path, is_v05: bool, extra_body: &str) -> FakeWtype {
        let program = dir.join("wtype");
        let args_log = dir.join("args.log");
        let env_log = dir.join("env.log");
        let stdin_log = dir.join("stdin.log");
        let probe_log = dir.join("probe.log");
        let probe_stderr = if is_v05 {
            "Wayland connection failed"
        } else {
            "Invalid modifier name 'mod1'"
        };
        let script = format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"-M\" ] && [ \"$2\" = \"mod1\" ]; then\n\
               echo probe >> '{probe}'\n\
               echo \"{probe_stderr}\" >&2\n\
               exit 1\n\
             fi\n\
             {extra_body}\n\
             IFS='|'; echo \"$*\" >> '{args}'\n\
             echo \"LC_ALL=${{LC_ALL}}\" >> '{env}'\n\
             has_stdin=0\n\
             for a in \"$@\"; do\n\
               if [ \"$a\" = \"-\" ]; then has_stdin=1; fi\n\
             done\n\
             if [ \"$has_stdin\" = \"1\" ]; then\n\
               cat >> '{stdin}'\n\
             fi\n",
            probe = probe_log.display(),
            probe_stderr = probe_stderr,
            extra_body = extra_body,
            args = args_log.display(),
            env = env_log.display(),
            stdin = stdin_log.display(),
        );
        crate::test_support::write_script(&program, &script);
        FakeWtype {
            program,
            args_log,
            env_log,
            stdin_log,
            probe_log,
        }
    }

    fn read_lines(path: &Path) -> Vec<String> {
        std::fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn fake_hyprctl(dir: &Path, body: &str) -> (PathBuf, PathBuf) {
        let log = dir.join("hyprctl.log");
        let program = dir.join("hyprctl");
        crate::test_support::write_script(
            &program,
            &format!(
                "#!/bin/sh\nIFS='|'; echo \"$*\" >> '{}'\n{}\n",
                log.display(),
                body
            ),
        );
        (program, log)
    }

    #[test]
    fn test_new() {
        let output = WtypeOutput::new(false, None, 0, 0, false, false);
        assert!(!output.auto_submit);
        assert_eq!(output.type_delay_ms, 0);
        assert_eq!(output.pre_type_delay_ms, 0);
        assert!(!output.shift_enter_newlines);
    }

    #[test]
    fn test_new_with_enter() {
        let output = WtypeOutput::new(true, None, 0, 0, false, false);
        assert!(output.auto_submit);
    }

    #[test]
    fn test_new_with_type_delay() {
        let output = WtypeOutput::new(false, None, 50, 0, false, false);
        assert!(!output.auto_submit);
        assert_eq!(output.type_delay_ms, 50);
        assert_eq!(output.pre_type_delay_ms, 0);
    }

    #[test]
    fn test_new_with_pre_type_delay() {
        let output = WtypeOutput::new(false, None, 0, 200, false, false);
        assert_eq!(output.type_delay_ms, 0);
        assert_eq!(output.pre_type_delay_ms, 200);
    }

    #[test]
    fn test_new_with_shift_enter_newlines() {
        let output = WtypeOutput::new(false, None, 0, 0, true, false);
        assert!(output.shift_enter_newlines);
    }

    #[test]
    fn test_new_with_shift_prefix() {
        let output = WtypeOutput::new(false, None, 0, 0, false, true);
        assert!(output.shift_prefix);
    }

    #[test]
    fn chunk_for_wtype_keymap_leaves_ascii_unchanged() {
        let ascii = "The quick brown fox jumps over the lazy dog 0123456789!";
        assert_eq!(
            chunk_for_wtype_keymap(ascii, WTYPE_MAX_UNIQUE_CHARS),
            vec![ascii]
        );
    }

    #[test]
    fn chunk_for_wtype_keymap_keeps_short_and_repeated_cjk_in_one_chunk() {
        assert!(chunk_for_wtype_keymap("", WTYPE_MAX_UNIQUE_CHARS).is_empty());
        assert_eq!(
            chunk_for_wtype_keymap("日本語", WTYPE_MAX_UNIQUE_CHARS),
            vec!["日本語"]
        );
        let repeated = "日本語日本語日本語日本語日本語";
        assert_eq!(
            chunk_for_wtype_keymap(repeated, WTYPE_MAX_UNIQUE_CHARS),
            vec![repeated]
        );
    }

    #[test]
    fn chunk_for_wtype_keymap_caps_unique_chars_in_long_cjk() {
        let text =
            "今日は良い天気ですね。明日は東京に行って友達と美味しいラーメンを食べる予定です。";
        let chunks = chunk_for_wtype_keymap(text, WTYPE_MAX_UNIQUE_CHARS);
        assert!(
            chunks.len() > 1,
            "expected multiple chunks, got {:?}",
            chunks
        );
        assert_eq!(chunks.concat(), text);
        for chunk in &chunks {
            let unique: HashSet<char> = chunk.chars().collect();
            assert!(
                unique.len() <= WTYPE_MAX_UNIQUE_CHARS,
                "chunk {:?} had {} unique chars (max {})",
                chunk,
                unique.len(),
                WTYPE_MAX_UNIQUE_CHARS
            );
        }
    }

    #[test]
    fn chunk_for_wtype_keymap_handles_mixed_ascii_and_cjk() {
        let text = "Voxtypeを使って長い日本語の文章を正確に入力できるかテストします。";
        let chunks = chunk_for_wtype_keymap(text, WTYPE_MAX_UNIQUE_CHARS);
        assert!(chunks.len() > 1);
        assert_eq!(chunks.concat(), text);
        for chunk in &chunks {
            let unique: HashSet<char> = chunk.chars().collect();
            assert!(unique.len() <= WTYPE_MAX_UNIQUE_CHARS);
        }
    }

    /// #1306: transcript text is piped over stdin (`wtype -`) with
    /// `LC_ALL=C.UTF-8` and never appears in `argv`.
    #[tokio::test]
    async fn pipes_text_via_stdin_sets_utf8_locale_and_keeps_transcript_out_of_argv() {
        let dir = tempfile::tempdir().unwrap();
        let fake = make_fake_wtype(dir.path(), true, "");
        let output = WtypeOutput::new(false, None, 15, 40, false, false)
            .with_program(&fake.program)
            .with_hyprctl(None);

        let secret = "top-secret café 🚀";
        output.output(secret).await.unwrap();

        let args = read_lines(&fake.args_log);
        assert!(!args.is_empty());
        for call in &args {
            assert_eq!(call, "-s|40|-d|15|-");
            assert!(!call.contains("top-secret"), "argv leaked text: {call}");
            assert!(!call.contains("café"), "argv leaked text: {call}");
            assert!(!call.contains("--"), "unexpected -- arg: {call}");
        }

        let envs = read_lines(&fake.env_log);
        assert_eq!(envs.len(), args.len());
        for line in &envs {
            assert_eq!(line, "LC_ALL=C.UTF-8");
        }

        let piped = std::fs::read_to_string(&fake.stdin_log).unwrap();
        assert_eq!(piped, secret);
        assert!(
            !fake.probe_log.exists(),
            "shift_prefix=false must not probe wtype version"
        );
    }

    /// #1306: debug logs record char/byte counts only, never transcript content.
    #[tokio::test(flavor = "current_thread")]
    async fn debug_logs_omit_transcript_text_and_record_lengths() {
        const TEST: &str =
            "output::wtype::tests::debug_logs_omit_transcript_text_and_record_lengths";
        if !crate::test_support::own_process(TEST, |_| {}) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let fake = make_fake_wtype(dir.path(), true, "");
        let output = WtypeOutput::new(false, None, 0, 0, false, false)
            .with_program(&fake.program)
            .with_hyprctl(None);

        let capture = crate::test_support::LogCapture::at(tracing::Level::DEBUG);
        let secret = "hunter2-private-café";
        output.output(secret).await.unwrap();

        let logs = capture.text();
        assert!(
            !logs.contains("hunter2") && !logs.contains("private") && !logs.contains("café"),
            "debug log leaked transcript text:\n{logs}"
        );
        assert!(
            logs.contains("Running: wtype - (stdin)"),
            "expected wtype - debug entry:\n{logs}"
        );
        assert!(
            logs.contains("chars=") && logs.contains("bytes="),
            "expected char/byte lengths in debug log:\n{logs}"
        );
    }

    /// #1307: `auto_submit` appends a literal `\n` over stdin (`wtype -`) and
    /// never invokes `wtype -k Return`.
    #[tokio::test]
    async fn auto_submit_sends_literal_newline_over_stdin_never_k_return() {
        let dir = tempfile::tempdir().unwrap();
        let fake = make_fake_wtype(dir.path(), true, "");
        let output = WtypeOutput::new(true, Some(" ".to_string()), 10, 25, false, false)
            .with_program(&fake.program)
            .with_hyprctl(None);

        output.output("hello world").await.unwrap();

        let args = read_lines(&fake.args_log);
        assert_eq!(args, vec!["-s|25|-d|10|-"]);
        assert_eq!(
            std::fs::read_to_string(&fake.stdin_log).unwrap(),
            "hello world \n"
        );
    }

    /// #1307: chunked non-ASCII text with `append_text` and `auto_submit`
    /// delivers Enter exactly once at the very end without `-k Return`.
    #[tokio::test]
    async fn auto_submit_with_chunked_cjk_sends_single_trailing_newline() {
        let dir = tempfile::tempdir().unwrap();
        let fake = make_fake_wtype(dir.path(), true, "");
        let output = WtypeOutput::new(true, Some("。".to_string()), 0, 0, false, false)
            .with_program(&fake.program)
            .with_hyprctl(None);

        let text = "今日は良い天気ですね明日は東京に行って友達とラーメンを食べます";
        output.output(text).await.unwrap();

        let args = read_lines(&fake.args_log);
        assert!(args.len() > 1, "expected multi-chunk delivery: {args:?}");
        assert!(args.iter().all(|call| call == "-"), "{args:?}");
        let piped = std::fs::read_to_string(&fake.stdin_log).unwrap();
        assert_eq!(piped, format!("{text}。\n"));
        assert_eq!(piped.matches('\n').count(), 1);
    }

    /// #1307: `shift_enter_newlines` converts embedded newlines to Shift+Enter
    /// while still delivering `append_text` and `auto_submit` via stdin `\n`.
    #[tokio::test]
    async fn shift_enter_newlines_combines_cleanly_with_auto_submit() {
        let dir = tempfile::tempdir().unwrap();
        let fake = make_fake_wtype(dir.path(), true, "");
        let output = WtypeOutput::new(true, Some(" ".to_string()), 0, 0, true, false)
            .with_program(&fake.program)
            .with_hyprctl(None);

        output.output("line one\nline two").await.unwrap();

        let args = read_lines(&fake.args_log);
        assert_eq!(args, vec!["-", "-M|shift|-k|Return|-m|shift", "-"]);
        assert_eq!(
            std::fs::read_to_string(&fake.stdin_log).unwrap(),
            "line oneline two \n"
        );

        // Trailing newline with no append_text sends Enter via `wtype -` stdin,
        // never bare `-k Return`.
        let dir2 = tempfile::tempdir().unwrap();
        let fake2 = make_fake_wtype(dir2.path(), true, "");
        let output2 = WtypeOutput::new(true, None, 0, 0, true, false)
            .with_program(&fake2.program)
            .with_hyprctl(None);

        output2.output("only line\n").await.unwrap();
        let args2 = read_lines(&fake2.args_log);
        assert_eq!(args2, vec!["-", "-M|shift|-k|Return|-m|shift", "-"]);
        assert_eq!(
            std::fs::read_to_string(&fake2.stdin_log).unwrap(),
            "only line\n"
        );
    }

    /// #1307: `wtype_shift_prefix` is skipped on `wtype >= 0.5` (where `-P/-p`
    /// disables printable keycode mapping and re-triggers atx/wtype#71) and
    /// preserved on `wtype < 0.5`, with the probe cached after the first run.
    #[tokio::test]
    async fn shift_prefix_skipped_on_wtype_0_5_and_kept_on_legacy_wtype() {
        // wtype >= 0.5: probe detects v0.5 once and omits -P/-p.
        let dir_v05 = tempfile::tempdir().unwrap();
        let fake_v05 = make_fake_wtype(dir_v05.path(), true, "");
        assert!(probe_wtype_is_v05_or_newer(&fake_v05.program));
        let _ = std::fs::remove_file(&fake_v05.probe_log);

        let out_v05 = WtypeOutput::new(false, None, 0, 0, false, true)
            .with_program(&fake_v05.program)
            .with_hyprctl(None);
        out_v05.output("first").await.unwrap();
        out_v05.output("second").await.unwrap();

        assert_eq!(
            read_lines(&fake_v05.probe_log).len(),
            1,
            "v0.5 probe should be cached"
        );
        assert_eq!(read_lines(&fake_v05.args_log), vec!["-", "-"]);

        // wtype < 0.5: probe detects legacy wtype once and keeps -P/-p.
        let dir_v04 = tempfile::tempdir().unwrap();
        let fake_v04 = make_fake_wtype(dir_v04.path(), false, "");
        assert!(!probe_wtype_is_v05_or_newer(&fake_v04.program));
        let _ = std::fs::remove_file(&fake_v04.probe_log);

        let out_v04 = WtypeOutput::new(false, None, 0, 0, false, true)
            .with_program(&fake_v04.program)
            .with_hyprctl(None);
        out_v04.output("日本語").await.unwrap();
        out_v04.output("東京").await.unwrap();

        assert_eq!(
            read_lines(&fake_v04.probe_log).len(),
            1,
            "legacy probe should be cached"
        );
        assert_eq!(
            read_lines(&fake_v04.args_log),
            vec!["-P|Shift_L|-p|Shift_L|-", "-P|Shift_L|-p|Shift_L|-"]
        );
    }

    #[test]
    fn hyprland_xwayland_json_parsing() {
        assert!(hyprland_active_window_is_xwayland(
            r#"{"address":"0x1","class":"steam","xwayland":true}"#
        ));
        assert!(!hyprland_active_window_is_xwayland(
            r#"{"address":"0x1","class":"com.mitchellh.ghostty","xwayland":false}"#
        ));
        assert!(!hyprland_active_window_is_xwayland("{}"));
        assert!(!hyprland_active_window_is_xwayland(""));
        assert!(!hyprland_active_window_is_xwayland("not json"));
        assert!(!hyprland_active_window_is_xwayland(r#"{"class":"foo"}"#));
    }

    /// #1307 / atx/wtype#62: refuse to type into XWayland windows on Hyprland
    /// so Voxtype falls back to clipboard/next driver; allow Wayland windows
    /// and remain non-fatal when `hyprctl` is absent or errors.
    #[tokio::test]
    async fn xwayland_guard_blocks_xwayland_and_allows_native_or_missing_hyprctl() {
        // XWayland window -> InjectionFailed, wtype never invoked.
        let dir = tempfile::tempdir().unwrap();
        let fake = make_fake_wtype(dir.path(), true, "");
        let (hyprctl, hypr_log) = fake_hyprctl(
            dir.path(),
            r#"printf '{"class":"steam","xwayland":true}\n'"#,
        );
        let out = WtypeOutput::new(false, None, 0, 0, false, false)
            .with_program(&fake.program)
            .with_hyprctl(Some(hyprctl));

        let err = out.output("hello").await.unwrap_err();
        match err {
            OutputError::InjectionFailed(msg) => {
                assert!(msg.contains("XWayland"), "unexpected message: {msg}");
            }
            other => panic!("expected InjectionFailed, got {other:?}"),
        }
        assert_eq!(read_lines(&hypr_log), vec!["-j|activewindow"]);
        assert!(
            !fake.args_log.exists(),
            "wtype must not be spawned for XWayland windows"
        );

        // Native Wayland window -> proceeds normally.
        let dir2 = tempfile::tempdir().unwrap();
        let fake2 = make_fake_wtype(dir2.path(), true, "");
        let (hyprctl2, _) = fake_hyprctl(
            dir2.path(),
            r#"printf '{"class":"com.mitchellh.ghostty","xwayland":false}\n'"#,
        );
        let out2 = WtypeOutput::new(false, None, 0, 0, false, false)
            .with_program(&fake2.program)
            .with_hyprctl(Some(hyprctl2));
        out2.output("hello").await.unwrap();
        assert_eq!(std::fs::read_to_string(&fake2.stdin_log).unwrap(), "hello");

        // Missing or failing hyprctl -> non-fatal, wtype proceeds.
        let dir3 = tempfile::tempdir().unwrap();
        let fake3 = make_fake_wtype(dir3.path(), true, "");
        let out3 = WtypeOutput::new(false, None, 0, 0, false, false)
            .with_program(&fake3.program)
            .with_hyprctl(Some(PathBuf::from("/nonexistent/hyprctl")));
        out3.output("missing-ok").await.unwrap();
        assert_eq!(
            std::fs::read_to_string(&fake3.stdin_log).unwrap(),
            "missing-ok"
        );

        let dir4 = tempfile::tempdir().unwrap();
        let fake4 = make_fake_wtype(dir4.path(), true, "");
        let (hyprctl4, _) = fake_hyprctl(dir4.path(), "exit 1");
        let out4 = WtypeOutput::new(false, None, 0, 0, false, false)
            .with_program(&fake4.program)
            .with_hyprctl(Some(hyprctl4));
        out4.output("fail-ok").await.unwrap();
        assert_eq!(
            std::fs::read_to_string(&fake4.stdin_log).unwrap(),
            "fail-ok"
        );
    }

    /// Auto XWayland guard only invokes `hyprctl` when
    /// `HYPRLAND_INSTANCE_SIGNATURE` is set.
    #[tokio::test(flavor = "current_thread")]
    async fn xwayland_guard_auto_respects_hyprland_instance_signature() {
        const TEST: &str =
            "output::wtype::tests::xwayland_guard_auto_respects_hyprland_instance_signature";
        let scratch = tempfile::tempdir().unwrap();
        if !crate::test_support::own_process(TEST, |child| {
            let bin = scratch.path().join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            for name in ["sh", "cat", "printf"] {
                if let Ok(path) = which::which(name) {
                    let _ = std::os::unix::fs::symlink(path, bin.join(name));
                }
            }
            fake_hyprctl(&bin, r#"printf '{"class":"steam","xwayland":true}\n'"#);
            child
                .env("HOME", scratch.path())
                .env("PATH", &bin)
                .env_remove("HYPRLAND_INSTANCE_SIGNATURE");
        }) {
            return;
        }

        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let hypr_log = home.join("bin/hyprctl.log");
        let fake = make_fake_wtype(&home, true, "");
        let out = WtypeOutput::new(false, None, 0, 0, false, false).with_program(&fake.program);

        // Unset: hyprctl is never called, typing succeeds.
        out.output("off-hyprland").await.unwrap();
        assert!(!hypr_log.exists());
        assert_eq!(
            std::fs::read_to_string(&fake.stdin_log).unwrap(),
            "off-hyprland"
        );

        // Set: hyprctl reports xwayland=true, typing fails so fallback runs.
        std::env::set_var("HYPRLAND_INSTANCE_SIGNATURE", "test-instance");
        let err = out.output("on-hyprland").await.unwrap_err();
        assert!(matches!(err, OutputError::InjectionFailed(_)));
        assert_eq!(read_lines(&hypr_log), vec!["-j|activewindow"]);
    }

    #[tokio::test]
    async fn wtype_nonzero_exit_reports_stderr_and_missing_reports_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let fake = make_fake_wtype(
            dir.path(),
            true,
            "echo 'Compositor does not support the virtual keyboard protocol' >&2; exit 1",
        );
        let out = WtypeOutput::new(false, None, 0, 0, false, false)
            .with_program(&fake.program)
            .with_hyprctl(None);
        let err = out.output("hello").await.unwrap_err();
        match err {
            OutputError::InjectionFailed(msg) => {
                assert!(
                    msg.contains("virtual keyboard protocol"),
                    "expected wtype stderr in error: {msg}"
                );
            }
            other => panic!("expected InjectionFailed, got {other:?}"),
        }

        let missing = WtypeOutput::new(false, None, 0, 0, false, false)
            .with_program("/nonexistent/wtype")
            .with_hyprctl(None);
        assert!(matches!(
            missing.output("hello").await,
            Err(OutputError::WtypeNotFound)
        ));
    }
}
