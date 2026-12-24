//! ydotool-based text output
//!
//! Uses ydotool to simulate keyboard input. This works on all Wayland
//! compositors because ydotool uses the uinput kernel interface.
//!
//! Requires:
//! - ydotool installed
//! - ydotoold daemon running (systemctl --user start ydotool)
//! - Write access to /dev/uinput for ydotoold, preferably through a dedicated
//!   `uinput` group rather than `input` (docs/USER_MANUAL.md, "Giving dotool
//!   and ydotool access to uinput")

use super::TextOutput;
use crate::error::OutputError;
use crate::output::find_ydotool_socket;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

/// ydotool-based text output
/// Smallest delay that keeps KWin from dropping modifier key-up events.
const KDE_MIN_TYPE_DELAY_MS: u32 = 1;
/// Smallest delay that keeps GNOME/mutter from dropping Shift key-up events (#720).
const GNOME_MIN_TYPE_DELAY_MS: u32 = 10;

/// Compositor pacing rules for uinput key injection (#538, #552, #720).
///
/// With `type_delay_ms = 0`, ydotool blasts press/release pairs through
/// uinput and KWin or mutter can coalesce or drop the KEY_UP for modifiers.
/// A stuck Shift or Super then combines with every physical keypress (on
/// GNOME, every character after the first capital comes out in ALL CAPS).
///
/// An explicit non-zero delay is the user's choice and is left alone.
fn effective_type_delay_ms(configured_delay_ms: u32, current_desktop: Option<&str>) -> u32 {
    if configured_delay_ms != 0 {
        return configured_delay_ms;
    }

    let Some(desktop) = current_desktop else {
        return 0;
    };

    if desktop
        .split(':')
        .any(|component| component.eq_ignore_ascii_case("kde"))
    {
        KDE_MIN_TYPE_DELAY_MS
    } else if desktop
        .split(':')
        .any(|component| component.eq_ignore_ascii_case("gnome"))
    {
        GNOME_MIN_TYPE_DELAY_MS
    } else {
        0
    }
}

pub struct YdotoolOutput {
    /// Delay between keypresses in milliseconds
    type_delay_ms: u32,
    /// Delay before typing starts in milliseconds
    pre_type_delay_ms: u32,
    /// Whether ydotool supports --key-hold flag (added in newer versions)
    supports_key_hold: bool,
    /// Whether to send Enter key after output
    auto_submit: bool,
    /// Convert newlines to Shift+Enter (for apps where Enter submits) (#785)
    shift_enter_newlines: bool,
    /// Text to append after transcription (before auto_submit)
    append_text: Option<String>,
    /// Path to ydotoold socket, if found at a non-default location
    socket_path: Option<PathBuf>,
}

impl YdotoolOutput {
    /// Create a new ydotool output
    ///
    /// Detects ydotool capabilities at construction time.
    pub fn new(
        type_delay_ms: u32,
        pre_type_delay_ms: u32,
        auto_submit: bool,
        shift_enter_newlines: bool,
        append_text: Option<String>,
    ) -> Self {
        let supports_key_hold = Self::detect_key_hold_support();
        if supports_key_hold {
            tracing::debug!("ydotool supports --key-hold flag");
        } else {
            tracing::debug!("ydotool does not support --key-hold flag, using --key-delay only");
        }
        let socket_path = find_ydotool_socket();
        Self {
            type_delay_ms,
            pre_type_delay_ms,
            supports_key_hold,
            auto_submit,
            shift_enter_newlines,
            append_text,
            socket_path,
        }
    }

    /// Apply the discovered socket path to a ydotool Command, if any.
    fn apply_socket_env(&self, cmd: &mut Command) {
        if let Some(ref path) = self.socket_path {
            cmd.env("YDOTOOL_SOCKET", path);
        }
    }

    /// Detect if ydotool supports the --key-hold flag
    ///
    /// Older versions of ydotool don't have this flag and silently ignore it
    /// (exiting with code 0), which can cause subtle issues.
    fn detect_key_hold_support() -> bool {
        std::process::Command::new("ydotool")
            .args(["type", "--help"])
            .output()
            .map(|output| {
                let stdout = String::from_utf8_lossy(&output.stdout);
                let stderr = String::from_utf8_lossy(&output.stderr);
                stdout.contains("--key-hold") || stderr.contains("--key-hold")
            })
            .unwrap_or(false)
    }
    /// Type a text segment via `ydotool type`.
    async fn type_text(&self, text: &str, delay: u32) -> Result<(), OutputError> {
        let mut cmd = Command::new("ydotool");
        self.apply_socket_env(&mut cmd);
        cmd.arg("type");
        cmd.arg("--key-delay").arg(delay.to_string());
        if self.supports_key_hold {
            cmd.arg("--key-hold").arg(delay.to_string());
        }
        // The -- ensures text starting with - isn't treated as an option
        cmd.arg("--").arg(text);

        tracing::debug!(
            "Running: ydotool type --key-delay {} {} -- \"{}\"",
            delay,
            if self.supports_key_hold {
                format!("--key-hold {}", delay)
            } else {
                String::new()
            },
            text.chars().take(20).collect::<String>()
        );

        let output = cmd
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .await
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    OutputError::YdotoolNotFound
                } else {
                    OutputError::InjectionFailed(e.to_string())
                }
            })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if stderr.contains("socket") || stderr.contains("connect") || stderr.contains("daemon")
            {
                return Err(OutputError::YdotoolNotRunning);
            }
            return Err(OutputError::InjectionFailed(stderr.to_string()));
        }

        Ok(())
    }

    /// Output text with newlines converted to Shift+Enter keystrokes (#785).
    async fn output_with_shift_enter_newlines(
        &self,
        text: &str,
        delay: u32,
    ) -> Result<(), OutputError> {
        let args = shift_enter_args(delay);
        for (i, segment) in text.split('\n').enumerate() {
            if i > 0 {
                let mut cmd = Command::new("ydotool");
                self.apply_socket_env(&mut cmd);
                let output = cmd
                    .args(&args)
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped())
                    .output()
                    .await
                    .map_err(|e| {
                        OutputError::InjectionFailed(format!("ydotool Shift+Enter failed: {}", e))
                    })?;
                if !output.status.success() {
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    return Err(OutputError::InjectionFailed(stderr.to_string()));
                }
            }
            if !segment.is_empty() {
                self.type_text(segment, delay).await?;
            }
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl TextOutput for YdotoolOutput {
    async fn output(&self, text: &str) -> Result<(), OutputError> {
        if text.is_empty() {
            return Ok(());
        }

        // Pre-typing delay if configured
        if self.pre_type_delay_ms > 0 {
            tracing::debug!(
                "ydotool: sleeping {}ms before typing",
                self.pre_type_delay_ms
            );
            tokio::time::sleep(Duration::from_millis(self.pre_type_delay_ms as u64)).await;
        }

        // Always set delay explicitly (ydotool defaults to 12ms if not specified).
        // On KDE/GNOME a configured zero is raised so KWin/mutter do not drop
        // modifier key-up events and leave Shift or Super stuck (#538, #720).
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").ok();
        let delay = effective_type_delay_ms(self.type_delay_ms, desktop.as_deref());
        if delay != self.type_delay_ms {
            tracing::debug!(
                "ydotool: raising key delay from {}ms to {}ms on {} to avoid stuck modifiers",
                self.type_delay_ms,
                delay,
                desktop.as_deref().unwrap_or("desktop")
            );
        }

        if self.shift_enter_newlines && text.contains('\n') {
            self.output_with_shift_enter_newlines(text, delay).await?;
        } else {
            self.type_text(text, delay).await?;
        }

        // Append text if configured (e.g., a space to separate sentences)
        if let Some(ref append) = self.append_text {
            if let Err(e) = self.type_text(append, delay).await {
                tracing::warn!("Failed to append text: {}", e);
            }
        }

        // Send Enter key if configured
        // ydotool key uses evdev key codes: 28 is KEY_ENTER
        // Format: keycode:press (1) then keycode:release (0)
        if self.auto_submit {
            let mut enter_cmd = Command::new("ydotool");
            self.apply_socket_env(&mut enter_cmd);
            let enter_output = enter_cmd
                .args(["key", "28:1", "28:0"])
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .output()
                .await
                .map_err(|e| {
                    OutputError::InjectionFailed(format!("ydotool Enter failed: {}", e))
                })?;

            if !enter_output.status.success() {
                let stderr = String::from_utf8_lossy(&enter_output.stderr);
                tracing::warn!("Failed to send Enter key: {}", stderr);
            }
        }

        Ok(())
    }

    async fn is_available(&self) -> bool {
        // Check if ydotool exists in PATH
        if !super::on_path("ydotool") {
            return false;
        }

        // Check if ydotoold is running by trying a no-op
        // ydotool type "" should succeed quickly if daemon is running
        let mut cmd = Command::new("ydotool");
        self.apply_socket_env(&mut cmd);
        cmd.args(["type", ""])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .map(|s| s.success())
            .unwrap_or(false)
    }

    fn name(&self) -> &'static str {
        "ydotool"
    }
}

/// Build `ydotool key` args for Shift+Enter. `--key-delay` is only passed
/// when configured; at 0 it is omitted so ydotool's own default delay applies
/// and apps don't miss a zero-length key press (#785).
fn shift_enter_args(type_delay_ms: u32) -> Vec<String> {
    let mut args = vec!["key".to_string()];
    if type_delay_ms > 0 {
        args.push("--key-delay".to_string());
        args.push(type_delay_ms.to_string());
    }
    args.extend(["42:1", "28:1", "28:0", "42:0"].map(String::from));
    args
}

#[cfg(test)]
mod tests {

    /// #538: a configured zero on KDE leaves Shift or Super stuck, which
    /// takes the whole desktop with it until ydotoold is restarted.
    #[test]
    fn kde_zero_delay_is_raised() {
        assert_eq!(effective_type_delay_ms(0, Some("KDE")), 1);
        assert_eq!(effective_type_delay_ms(0, Some("ubuntu:KDE")), 1);
        assert_eq!(effective_type_delay_ms(0, Some("kde")), 1);
    }

    /// #720: a configured zero on GNOME/mutter drops Shift key-up, causing
    /// all text after the first capital letter to arrive in uppercase.
    #[test]
    fn gnome_zero_delay_is_raised() {
        assert_eq!(effective_type_delay_ms(0, Some("GNOME")), 10);
        assert_eq!(effective_type_delay_ms(0, Some("ubuntu:GNOME")), 10);
        assert_eq!(effective_type_delay_ms(0, Some("pop:GNOME")), 10);
    }

    /// An explicit delay is the user's choice, including on KDE and GNOME.
    #[test]
    fn explicit_delay_is_never_overridden() {
        assert_eq!(effective_type_delay_ms(5, Some("KDE")), 5);
        assert_eq!(effective_type_delay_ms(12, Some("KDE")), 12);
        assert_eq!(effective_type_delay_ms(5, Some("GNOME")), 5);
    }

    /// Everywhere else keeps zero, which is faster and causes no trouble.
    #[test]
    fn other_desktops_keep_zero() {
        assert_eq!(effective_type_delay_ms(0, Some("Hyprland")), 0);
        assert_eq!(effective_type_delay_ms(0, Some("sway")), 0);
        assert_eq!(effective_type_delay_ms(0, None), 0);
    }
    use super::*;

    #[test]
    fn test_new() {
        let output = YdotoolOutput::new(10, 0, false, true, None);
        assert_eq!(output.type_delay_ms, 10);
        assert_eq!(output.pre_type_delay_ms, 0);
        assert!(!output.auto_submit);
        assert!(output.shift_enter_newlines);
        // supports_key_hold depends on system ydotool version, so we just check it's set
        let _ = output.supports_key_hold;
    }

    #[test]
    fn test_new_with_enter() {
        let output = YdotoolOutput::new(0, 0, true, true, None);
        assert_eq!(output.type_delay_ms, 0);
        assert!(output.auto_submit);
    }

    #[test]
    fn test_new_with_pre_type_delay() {
        let output = YdotoolOutput::new(0, 200, false, false, None);
        assert_eq!(output.type_delay_ms, 0);
        assert_eq!(output.pre_type_delay_ms, 200);
    }

    #[test]
    fn test_detect_key_hold_support() {
        // This test will pass regardless of ydotool version - it just shouldn't panic
        let _supports = YdotoolOutput::detect_key_hold_support();
    }

    #[test]
    fn test_shift_enter_args_default_delay() {
        assert_eq!(
            shift_enter_args(0),
            vec!["key", "42:1", "28:1", "28:0", "42:0"]
        );
    }

    #[test]
    fn test_shift_enter_args_with_delay() {
        assert_eq!(
            shift_enter_args(15),
            vec!["key", "--key-delay", "15", "42:1", "28:1", "28:0", "42:0"]
        );
    }
}
