//! wtype-based text output
//!
//! Uses wtype to simulate keyboard input on Wayland. This is the preferred
//! method on Wayland because:
//! - No daemon required (unlike ydotool)
//! - Better Unicode/CJK support
//!
//! Requires:
//! - wtype installed
//! - Running on Wayland (WAYLAND_DISPLAY set)

use super::TextOutput;
use crate::error::OutputError;
use std::collections::HashSet;
use std::process::Stdio;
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
    /// Prefix output with Shift press/release (workaround for CJK first char drop)
    shift_prefix: bool,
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
            auto_submit,
            append_text,
            type_delay_ms,
            pre_type_delay_ms,
            shift_enter_newlines,
            shift_prefix,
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

    /// Type a single chunk in one wtype invocation
    async fn type_text_chunk(&self, text: &str) -> Result<(), OutputError> {
        if text.is_empty() {
            return Ok(());
        }

        let mut cmd = Command::new("wtype");
        let mut debug_args = vec!["wtype".to_string()];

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

        // Add Shift prefix to prevent first CJK character drop in some apps
        if self.shift_prefix {
            cmd.arg("-P").arg("Shift_L").arg("-p").arg("Shift_L");
            debug_args.push("-P Shift_L -p Shift_L".to_string());
        }

        debug_args.push("--".to_string());
        debug_args.push(format!("\"{}\"", text.chars().take(20).collect::<String>()));
        tracing::debug!("Running: {}", debug_args.join(" "));

        let output = cmd
            .arg("--")
            .arg(text)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .await
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    OutputError::WtypeNotFound
                } else {
                    OutputError::InjectionFailed(e.to_string())
                }
            })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(OutputError::InjectionFailed(format!(
                "wtype failed: {}",
                stderr
            )));
        }

        Ok(())
    }

    /// Send Shift+Enter key combination using wtype
    async fn send_shift_enter(&self) -> Result<(), OutputError> {
        let output = Command::new("wtype")
            .args(["-M", "shift", "-k", "Return", "-m", "shift"])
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

    /// Send Enter key using wtype
    async fn send_enter(&self) -> Result<(), OutputError> {
        let output = Command::new("wtype")
            .args(["-k", "Return"])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .await
            .map_err(|e| OutputError::InjectionFailed(format!("wtype Enter failed: {}", e)))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            tracing::warn!("Failed to send Enter key: {}", stderr);
        }

        Ok(())
    }

    /// Output text with newlines converted to Shift+Enter
    async fn output_with_shift_enter_newlines(&self, text: &str) -> Result<(), OutputError> {
        let segments: Vec<&str> = text.split('\n').collect();

        for (i, segment) in segments.iter().enumerate() {
            // Type the text segment
            if !segment.is_empty() {
                self.type_text(segment).await?;
            }

            // Send Shift+Enter between segments (not after the last one)
            if i < segments.len() - 1 {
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

        // If shift_enter_newlines is enabled, process text with Shift+Enter for newlines
        if self.shift_enter_newlines && text.contains('\n') {
            self.output_with_shift_enter_newlines(text).await?;
        } else {
            self.type_text(text).await?;
        }

        // Append text if configured (e.g., a space to separate sentences)
        if let Some(ref append) = self.append_text {
            self.type_text(append).await?;
        }

        // Send Enter key if auto_submit is configured
        if self.auto_submit {
            self.send_enter().await?;
        }

        Ok(())
    }

    async fn is_available(&self) -> bool {
        // Just check if wtype exists in PATH
        // Don't check WAYLAND_DISPLAY - systemd services may not have it
        // wtype will fail naturally if Wayland isn't available
        super::on_path("wtype")
    }

    fn name(&self) -> &'static str {
        "wtype"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
