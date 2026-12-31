//! macOS paste-based text output (`pbcopy` + `Cmd+V` via CGEvent / osascript).
//!
//! Linux paste output (`src/output/paste.rs`) uses `wl-copy`/`xclip` and
//! `wtype`/`eitype`/`dotool`/`ydotool` with terminal-aware `ctrl+v` /
//! `ctrl+shift+v`. None of those exist on macOS, where every app — including
//! terminals — pastes with `Cmd+V`.
//!
//! Keeping keystroke parsing, AppleScript formatting, debug logging, and
//! remediation text platform-independent lets Linux CI unit-test every path
//! while only the CoreGraphics / `AXIsProcessTrusted` FFI is gated to macOS.

use super::clipboard_restore::{self, Snapshot};
use super::TextOutput;
use crate::error::OutputError;
use std::path::Path;
use std::process::Stdio;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

/// Default paste keystroke on macOS.
pub const MACOS_DEFAULT_PASTE_KEYS: &str = "cmd+v";

/// macOS Carbon virtual keycode for Return (`kVK_Return`).
pub const MACOS_KEYCODE_RETURN: u16 = 0x24;

/// Modifiers supported for macOS paste chords.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacosModifier {
    Command,
    Control,
    Option,
    Shift,
}

impl MacosModifier {
    fn parse(raw: &str) -> Option<Self> {
        match raw.to_ascii_lowercase().as_str() {
            "cmd" | "command" | "meta" | "super" | "logo" | "win" | "leftmeta" | "rightmeta"
            | "leftcmd" | "rightcmd" => Some(Self::Command),
            "ctrl" | "control" | "leftctrl" | "rightctrl" | "lctrl" => Some(Self::Control),
            "alt" | "opt" | "option" | "leftalt" | "rightalt" | "lalt" => Some(Self::Option),
            "shift" | "leftshift" | "rightshift" | "lshift" => Some(Self::Shift),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Command => "cmd",
            Self::Control => "ctrl",
            Self::Option => "opt",
            Self::Shift => "shift",
        }
    }

    fn applescript_modifier(self) -> &'static str {
        match self {
            Self::Command => "command down",
            Self::Control => "control down",
            Self::Option => "option down",
            Self::Shift => "shift down",
        }
    }
}

/// Parsed macOS paste keystroke (defaults to `cmd+v`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacosPasteKeystroke {
    modifiers: Vec<MacosModifier>,
    key: String,
}

impl MacosPasteKeystroke {
    /// Default macOS paste chord (`cmd+v`).
    pub fn default_cmd_v() -> Self {
        Self {
            modifiers: vec![MacosModifier::Command],
            key: "v".to_string(),
        }
    }

    /// Parse a keystroke string like `"cmd+v"` or `"cmd+shift+v"`.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let parts: Vec<&str> = raw.split('+').map(str::trim).collect();
        if parts.is_empty() || parts.iter().any(|p| p.is_empty()) {
            return Err("Invalid keystroke format".to_string());
        }

        let key = normalize_macos_key(parts.last().unwrap())
            .ok_or_else(|| format!("Unsupported macOS paste key '{}'", parts.last().unwrap()))?;

        let mut modifiers = Vec::new();
        for raw_mod in &parts[..parts.len() - 1] {
            let modifier = MacosModifier::parse(raw_mod)
                .ok_or_else(|| format!("Unknown macOS modifier '{}'", raw_mod))?;
            if !modifiers.contains(&modifier) {
                modifiers.push(modifier);
            }
        }

        Ok(Self { modifiers, key })
    }

    /// Resolve `[output] paste_keys` for macOS.
    ///
    /// Unset, empty, or `"auto"` resolves to `cmd+v` (macOS terminals and GUI
    /// apps all share `Cmd+V`). Invalid explicit values warn and fall back to
    /// `cmd+v`.
    pub fn resolve(paste_keys: Option<&str>) -> Self {
        let Some(raw) = paste_keys.map(str::trim).filter(|s| !s.is_empty()) else {
            return Self::default_cmd_v();
        };
        if raw.eq_ignore_ascii_case("auto") {
            return Self::default_cmd_v();
        }
        Self::parse(raw).unwrap_or_else(|e| {
            tracing::warn!(
                "Invalid paste_keys '{}' on macOS: {}, using {}",
                raw,
                e,
                MACOS_DEFAULT_PASTE_KEYS
            );
            Self::default_cmd_v()
        })
    }

    /// Apple Carbon virtual keycode (`Events.h`) for this chord's main key.
    pub fn carbon_keycode(&self) -> Option<u16> {
        macos_carbon_keycode(&self.key)
    }

    /// Modifiers in this chord.
    pub fn modifiers(&self) -> &[MacosModifier] {
        &self.modifiers
    }

    /// AppleScript snippet that triggers this chord via System Events.
    pub fn to_applescript(&self) -> String {
        let using = if self.modifiers.is_empty() {
            String::new()
        } else {
            let mods: Vec<&str> = self
                .modifiers
                .iter()
                .map(|m| m.applescript_modifier())
                .collect();
            format!(" using {{{}}}", mods.join(", "))
        };

        if self.key == "return" {
            format!(
                "tell application \"System Events\" to key code {}{}",
                MACOS_KEYCODE_RETURN, using
            )
        } else {
            format!(
                "tell application \"System Events\" to keystroke \"{}\"{}",
                self.key, using
            )
        }
    }

    /// Debug log line describing the configured macOS paste mechanism.
    pub fn debug_summary(&self) -> String {
        format!(
            "Paste keystroke configured (macOS): {} (via pbcopy + CGEvent/osascript)",
            self
        )
    }
}

impl std::fmt::Display for MacosPasteKeystroke {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for modifier in &self.modifiers {
            write!(f, "{}+", modifier.as_str())?;
        }
        f.write_str(&self.key)
    }
}

fn normalize_macos_key(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    match lower.as_str() {
        "enter" | "return" => Some("return".to_string()),
        k if k.len() == 1 && k.as_bytes()[0].is_ascii_lowercase() => Some(k.to_string()),
        _ => None,
    }
}

fn macos_carbon_keycode(key: &str) -> Option<u16> {
    match key {
        "a" => Some(0x00),
        "s" => Some(0x01),
        "d" => Some(0x02),
        "f" => Some(0x03),
        "h" => Some(0x04),
        "g" => Some(0x05),
        "z" => Some(0x06),
        "x" => Some(0x07),
        "c" => Some(0x08),
        "v" => Some(0x09),
        "b" => Some(0x0B),
        "q" => Some(0x0C),
        "w" => Some(0x0D),
        "e" => Some(0x0E),
        "r" => Some(0x0F),
        "y" => Some(0x10),
        "t" => Some(0x11),
        "o" => Some(0x1F),
        "u" => Some(0x20),
        "i" => Some(0x22),
        "p" => Some(0x23),
        "return" => Some(MACOS_KEYCODE_RETURN),
        "l" => Some(0x25),
        "j" => Some(0x26),
        "k" => Some(0x28),
        "n" => Some(0x2D),
        "m" => Some(0x2E),
        _ => None,
    }
}

/// Pure availability predicate for macOS paste output so unit tests run on
/// every platform.
pub fn is_available_with(is_macos: bool, has_pbcopy: bool) -> bool {
    is_macos && has_pbcopy
}

/// True when `exe_path` looks like a CLI or Homebrew binary rather than
/// `Voxtype.app`, which changes which entry macOS TCC checks for Accessibility.
fn looks_like_cli_or_homebrew_binary(exe_path: &Path) -> bool {
    let s = exe_path.to_string_lossy();
    !s.contains(".app/Contents/MacOS/")
        && (s.contains("/opt/homebrew/")
            || s.contains("/usr/local/")
            || s.contains("/Cellar/")
            || s.contains("/.local/bin/"))
}

/// Actionable macOS Accessibility permission remediation, covering ad-hoc
/// signature updates and CLI/Homebrew symlink TCC mismatches (#1315).
pub fn accessibility_remediation(exe_path: Option<&Path>) -> String {
    let target_note = match exe_path {
        Some(path) if looks_like_cli_or_homebrew_binary(path) => format!(
            "Running CLI binary ({}) inherits Accessibility from your terminal app, not Voxtype.app \
             (symlinks such as /opt/homebrew/bin/voxtype do not share Voxtype.app's TCC grant); \
             grant Accessibility to your terminal or launch Voxtype.app instead.",
            path.display()
        ),
        Some(path) if path.to_string_lossy().contains(".app/Contents/MacOS/") => {
            "Grant Accessibility to Voxtype.app.".to_string()
        }
        _ => {
            "Grant Accessibility to Voxtype.app (or to your terminal when running voxtype via CLI/Homebrew)."
                .to_string()
        }
    };

    format!(
        "Grant Accessibility permission in System Settings > Privacy & Security > Accessibility. \
         {target_note} \
         If an entry is already enabled after an update (ad-hoc code signature change), \
         remove (-) and re-add it or run `tccutil reset Accessibility io.voxtype.daemon`, \
         then restart voxtype."
    )
}

/// Check macOS Accessibility permission via `AXIsProcessTrusted()`.
#[cfg(target_os = "macos")]
pub fn is_accessibility_trusted() -> bool {
    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrusted() -> bool;
    }
    // SAFETY: AXIsProcessTrusted takes no arguments and has no preconditions.
    unsafe { AXIsProcessTrusted() }
}

/// Native macOS paste output (`pbcopy` + `Cmd+V` via CGEvent with osascript fallback).
pub struct MacosPasteOutput {
    auto_submit: bool,
    append_text: Option<String>,
    keystroke: MacosPasteKeystroke,
    pre_type_delay_ms: u32,
    restore_clipboard: bool,
    restore_clipboard_delay_ms: u32,
}

impl MacosPasteOutput {
    pub fn new(
        auto_submit: bool,
        append_text: Option<String>,
        paste_keys: Option<String>,
        pre_type_delay_ms: u32,
        restore_clipboard: bool,
        restore_clipboard_delay_ms: u32,
    ) -> Self {
        let keystroke = MacosPasteKeystroke::resolve(paste_keys.as_deref());
        tracing::debug!("{}", keystroke.debug_summary());

        Self {
            auto_submit,
            append_text,
            keystroke,
            pre_type_delay_ms,
            restore_clipboard,
            restore_clipboard_delay_ms,
        }
    }

    /// Configured paste keystroke (exposed for testing).
    pub fn keystroke(&self) -> &MacosPasteKeystroke {
        &self.keystroke
    }

    async fn copy_to_pbcopy(&self, text: &str) -> Result<(), OutputError> {
        let mut child = Command::new("pbcopy")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    OutputError::InjectionFailed("pbcopy not found".to_string())
                } else {
                    OutputError::InjectionFailed(format!("Failed to spawn pbcopy: {}", e))
                }
            })?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(text.as_bytes())
                .await
                .map_err(|e| OutputError::InjectionFailed(format!("pbcopy write failed: {}", e)))?;
            drop(stdin);
        }

        let output = child
            .wait_with_output()
            .await
            .map_err(|e| OutputError::InjectionFailed(format!("pbcopy wait failed: {}", e)))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(OutputError::InjectionFailed(format!(
                "pbcopy failed: {}",
                stderr.trim()
            )));
        }

        Ok(())
    }

    #[cfg(target_os = "macos")]
    fn cgevent_flags(modifiers: &[MacosModifier]) -> core_graphics::event::CGEventFlags {
        use core_graphics::event::CGEventFlags;
        let mut flags = CGEventFlags::empty();
        for modifier in modifiers {
            match modifier {
                MacosModifier::Command => flags |= CGEventFlags::CGEventFlagCommand,
                MacosModifier::Control => flags |= CGEventFlags::CGEventFlagControl,
                MacosModifier::Option => flags |= CGEventFlags::CGEventFlagAlternate,
                MacosModifier::Shift => flags |= CGEventFlags::CGEventFlagShift,
            }
        }
        flags
    }

    #[cfg(target_os = "macos")]
    async fn send_cgevent_key(
        keycode: u16,
        modifiers: Vec<MacosModifier>,
    ) -> Result<(), OutputError> {
        use core_graphics::event::{CGEvent, CGEventTapLocation};
        use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};

        if !is_accessibility_trusted() {
            return Err(OutputError::InjectionFailed(accessibility_remediation(
                std::env::current_exe().ok().as_deref(),
            )));
        }

        let flags = Self::cgevent_flags(&modifiers);
        tokio::task::spawn_blocking(move || {
            let source =
                CGEventSource::new(CGEventSourceStateID::HIDSystemState).map_err(|_| {
                    OutputError::InjectionFailed("Failed to create CGEventSource".into())
                })?;

            let key_down =
                CGEvent::new_keyboard_event(source.clone(), keycode, true).map_err(|_| {
                    OutputError::InjectionFailed("Failed to create CGEvent key down".into())
                })?;
            key_down.set_flags(flags);
            key_down.post(CGEventTapLocation::HID);

            let key_up = CGEvent::new_keyboard_event(source, keycode, false).map_err(|_| {
                OutputError::InjectionFailed("Failed to create CGEvent key up".into())
            })?;
            key_up.set_flags(flags);
            key_up.post(CGEventTapLocation::HID);

            Ok(())
        })
        .await
        .map_err(|e| {
            OutputError::InjectionFailed(format!("CGEvent paste task join error: {}", e))
        })?
    }

    #[cfg(target_os = "macos")]
    async fn send_osascript(script: &str) -> Result<(), OutputError> {
        let output = Command::new("osascript")
            .args(["-e", script])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .await
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    OutputError::InjectionFailed("osascript not found".to_string())
                } else {
                    OutputError::InjectionFailed(format!("osascript failed: {}", e))
                }
            })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let lower = stderr.to_ascii_lowercase();
            if lower.contains("not allowed") || lower.contains("accessibility") {
                return Err(OutputError::InjectionFailed(accessibility_remediation(
                    std::env::current_exe().ok().as_deref(),
                )));
            }
            return Err(OutputError::InjectionFailed(format!(
                "osascript paste failed: {}",
                stderr.trim()
            )));
        }

        Ok(())
    }

    #[cfg(target_os = "macos")]
    async fn simulate_paste_keystroke(&self) -> Result<(), OutputError> {
        if let Some(keycode) = self.keystroke.carbon_keycode() {
            match Self::send_cgevent_key(keycode, self.keystroke.modifiers().to_vec()).await {
                Ok(()) => {
                    tracing::debug!(
                        "macOS paste keystroke ({}) sent via CGEvent",
                        self.keystroke
                    );
                    return Ok(());
                }
                Err(e) => {
                    tracing::debug!(
                        "CGEvent paste ({}) failed ({}); falling back to osascript",
                        self.keystroke,
                        e
                    );
                }
            }
        }

        let script = self.keystroke.to_applescript();
        tracing::debug!("Running macOS paste via osascript: {}", script);
        Self::send_osascript(&script).await?;
        tracing::debug!(
            "macOS paste keystroke ({}) sent via osascript",
            self.keystroke
        );
        Ok(())
    }

    #[cfg(not(target_os = "macos"))]
    async fn simulate_paste_keystroke(&self) -> Result<(), OutputError> {
        Err(OutputError::InjectionFailed(
            "macOS paste output is only supported on macOS".to_string(),
        ))
    }

    #[cfg(target_os = "macos")]
    async fn send_enter(&self) {
        if Self::send_cgevent_key(MACOS_KEYCODE_RETURN, Vec::new())
            .await
            .is_ok()
        {
            return;
        }
        let script = format!(
            "tell application \"System Events\" to key code {}",
            MACOS_KEYCODE_RETURN
        );
        if let Err(e) = Self::send_osascript(&script).await {
            tracing::warn!("Failed to send Return after macOS paste: {}", e);
        }
    }

    #[cfg(not(target_os = "macos"))]
    async fn send_enter(&self) {}
}

#[async_trait::async_trait]
impl TextOutput for MacosPasteOutput {
    async fn output(&self, text: &str) -> Result<(), OutputError> {
        if text.is_empty() {
            return Ok(());
        }

        let snapshot = if self.restore_clipboard {
            let pending = clipboard_restore::take_pending().await;
            let snapshot =
                clipboard_restore::merge_pending(clipboard_restore::snapshot().await, pending);
            match &snapshot {
                Snapshot::Saved(_) => tracing::debug!("Saved clipboard content for restoration"),
                Snapshot::Empty => tracing::debug!("Clipboard was empty, nothing to restore"),
                Snapshot::Failed(e) => tracing::warn!(
                    "Could not save the clipboard ({}); pasting anyway, and the clipboard will keep the dictation",
                    e
                ),
            }
            snapshot
        } else {
            Snapshot::Empty
        };

        let text_to_paste =
            super::apply_append_text(text, self.append_text.as_deref()).into_owned();

        // Step 1: Copy to macOS pasteboard via pbcopy
        let copy_started = std::time::Instant::now();
        self.copy_to_pbcopy(&text_to_paste).await?;

        // Step 2: Wait briefly so pasteboard updates settle before Cmd+V
        if self.pre_type_delay_ms > 0 {
            tracing::debug!(
                copy_ms = copy_started.elapsed().as_millis() as u64,
                delay_ms = self.pre_type_delay_ms,
                "macos paste: pbcopy complete, waiting before {}",
                self.keystroke
            );
            tokio::time::sleep(std::time::Duration::from_millis(
                self.pre_type_delay_ms as u64,
            ))
            .await;
        }

        // Step 3: Trigger Cmd+V via CGEvent (or osascript fallback)
        self.simulate_paste_keystroke().await?;

        // Step 4: Send Return if auto_submit is enabled
        if self.auto_submit {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            self.send_enter().await;
        }

        // Step 5: Restore prior clipboard if configured
        if let Snapshot::Saved(original) = snapshot {
            clipboard_restore::schedule_restore(
                original,
                text_to_paste.as_bytes().to_vec(),
                std::time::Duration::from_millis(self.restore_clipboard_delay_ms as u64),
                None,
            );
        }

        tracing::info!(
            "Text pasted via pbcopy + {} ({} chars)",
            self.keystroke,
            text.len()
        );
        Ok(())
    }

    async fn is_available(&self) -> bool {
        is_available_with(cfg!(target_os = "macos"), super::on_path("pbcopy"))
    }

    fn name(&self) -> &'static str {
        "paste (pbcopy + Cmd+V)"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_and_auto_paste_keys_resolve_to_cmd_v() {
        for configured in [None, Some(""), Some("auto"), Some(" AUTO ")] {
            let ks = MacosPasteKeystroke::resolve(configured);
            assert_eq!(ks.to_string(), "cmd+v");
            assert_eq!(ks.modifiers(), &[MacosModifier::Command]);
            assert_eq!(ks.carbon_keycode(), Some(0x09));
            assert_eq!(
                ks.to_applescript(),
                r#"tell application "System Events" to keystroke "v" using {command down}"#
            );
        }
    }

    #[test]
    fn explicit_macos_paste_keys_parse_and_invalid_ones_fall_back_to_cmd_v() {
        let shift_paste = MacosPasteKeystroke::resolve(Some("command+shift+v"));
        assert_eq!(shift_paste.to_string(), "cmd+shift+v");
        assert_eq!(
            shift_paste.to_applescript(),
            r#"tell application "System Events" to keystroke "v" using {command down, shift down}"#
        );

        let ret = MacosPasteKeystroke::resolve(Some("cmd+enter"));
        assert_eq!(ret.to_string(), "cmd+return");
        assert_eq!(ret.carbon_keycode(), Some(MACOS_KEYCODE_RETURN));
        assert_eq!(
            ret.to_applescript(),
            r#"tell application "System Events" to key code 36 using {command down}"#
        );

        // Linux-only / malformed specs safely fall back to cmd+v on macOS.
        assert_eq!(
            MacosPasteKeystroke::resolve(Some("shift+insert")).to_string(),
            "cmd+v"
        );
        assert_eq!(
            MacosPasteKeystroke::resolve(Some("cmd+")).to_string(),
            "cmd+v"
        );
    }

    #[test]
    fn macos_paste_debug_summary_never_mentions_linux_keystrokes_or_drivers() {
        let output = MacosPasteOutput::new(false, None, None, 20, false, 200);
        let summary = output.keystroke().debug_summary();
        assert!(summary.contains("cmd+v"), "{summary}");
        assert!(summary.contains("pbcopy"), "{summary}");
        assert!(summary.contains("CGEvent"), "{summary}");
        assert!(summary.contains("osascript"), "{summary}");
        for forbidden in [
            "ctrl+v",
            "ctrl+shift+v",
            "TerminalAware",
            "Wtype",
            "Eitype",
            "Dotool",
            "Ydotool",
        ] {
            assert!(
                !summary.contains(forbidden),
                "macOS paste log must not mention Linux concept '{forbidden}': {summary}"
            );
        }
    }

    #[test]
    fn availability_requires_macos_and_pbcopy_not_linux_tools() {
        assert!(is_available_with(true, true));
        assert!(!is_available_with(true, false));
        assert!(!is_available_with(false, true));
        assert!(!is_available_with(false, false));
    }

    #[test]
    fn accessibility_remediation_covers_homebrew_tcc_and_adhoc_signing() {
        let brew = accessibility_remediation(Some(Path::new("/opt/homebrew/bin/voxtype")));
        assert!(brew.contains("/opt/homebrew/bin/voxtype"), "{brew}");
        assert!(brew.contains("terminal"), "{brew}");
        assert!(
            brew.contains("tccutil reset Accessibility io.voxtype.daemon"),
            "{brew}"
        );
        assert!(brew.contains("ad-hoc"), "{brew}");

        let app = accessibility_remediation(Some(Path::new(
            "/Applications/Voxtype.app/Contents/MacOS/voxtype-bin",
        )));
        assert!(app.contains("Voxtype.app"), "{app}");
        assert!(
            app.contains("tccutil reset Accessibility io.voxtype.daemon"),
            "{app}"
        );
    }
}
