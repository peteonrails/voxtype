//! Paste-based text output
//!
//! Uses wl-copy to copy text to clipboard, then simulates a paste keystroke.
//! This works around non-US keyboard layout issues by avoiding direct typing.
//!
//! Requires:
//! - wl-copy installed (for clipboard access)
//! - wtype, eitype, dotool, or ydotool installed (for keystroke simulation)
//!   - wtype: Wayland-native, no daemon needed (preferred)
//!   - eitype: EI protocol, works on GNOME/KDE/Sway with libei
//!   - dotool: Works on X11/Wayland/TTY via uinput (uses dotoold/dotoolc when running)
//!   - ydotool: Works on X11/Wayland/TTY, requires ydotoold daemon

use super::clipboard_restore::{self, Snapshot};
use super::hyprland::HyprlandDispatch;
use super::session::{detect, DisplaySession};
use super::TextOutput;
use crate::config::OutputDriver;
use crate::error::OutputError;
use crate::output::find_ydotool_socket;
use crate::output::xclip::copy_to_x11_clipboard;
use std::process::Stdio;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

/// Minimum gap between key events sent via eitype for a paste chord (#823).
/// Without a gap, eitype emits modifier press and key tap with the same
/// timestamp, which remote-desktop clients like NoMachine can drop.
const EITYPE_MIN_PASTE_DELAY_MS: u32 = 10;

/// Keystroke-capable drivers, in the order tried when the configured
/// `driver_order` doesn't name any of them. clipboard/xclip have no
/// keystroke-simulation path, so they never appear here.
const DEFAULT_KEYSTROKE_DRIVER_ORDER: [OutputDriver; 4] = [
    OutputDriver::Wtype,
    OutputDriver::Eitype,
    OutputDriver::Dotool,
    OutputDriver::Ydotool,
];

/// Filter a configured `[output] driver_order` down to keystroke-capable
/// drivers, preserving relative order. `hyprland` is keystroke-capable but
/// opt-in: it is never in the default order, and it only works inside a
/// Hyprland session. When the configured order names none of
/// wtype/eitype/dotool/ydotool (e.g. `["clipboard"]` or `["hyprland"]`),
/// `DEFAULT_KEYSTROKE_DRIVER_ORDER` is appended, so a session without
/// Hyprland still pastes the way it did before (#938).
fn resolve_keystroke_driver_order(configured: Option<&[OutputDriver]>) -> Vec<OutputDriver> {
    let mut filtered: Vec<OutputDriver> = configured
        .map(|order| {
            order
                .iter()
                .copied()
                .filter(|d| {
                    DEFAULT_KEYSTROKE_DRIVER_ORDER.contains(d) || *d == OutputDriver::Hyprland
                })
                .collect()
        })
        .unwrap_or_default();
    filtered.dedup();

    if !filtered
        .iter()
        .any(|d| DEFAULT_KEYSTROKE_DRIVER_ORDER.contains(d))
    {
        filtered.extend(DEFAULT_KEYSTROKE_DRIVER_ORDER);
    }
    filtered
}

/// `paste_keys` value that picks the keystroke per focused window.
pub const PASTE_KEYS_AUTO: &str = "auto";

/// Keystroke `auto` sends outside terminals.
const AUTO_DEFAULT_KEYS: &str = "ctrl+v";

/// Keystroke `auto` sends to terminals unless `paste_keys_terminal` says
/// otherwise. Ctrl+Shift+V is the clipboard paste binding of stock
/// Ghostty, Kitty, Alacritty, foot, WezTerm, Konsole and GNOME Terminal, and
/// Omarchy keeps it. Shift+Insert would be the other candidate, but most of
/// those terminals bind it to the primary selection unless remapped, which
/// pastes whatever was last highlighted instead of the transcription.
const AUTO_TERMINAL_KEYS: &str = "ctrl+shift+v";

/// Parsed paste keystroke (modifiers + key)
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedKeystroke {
    /// Modifier keys (e.g., ["ctrl"], ["shift"], ["ctrl", "shift"])
    modifiers: Vec<String>,
    /// The main key (e.g., "v", "insert")
    key: String,
}

/// wtype names the Super key `logo`; it rejects `super`, `meta` and `win`.
fn wtype_modifier(m: &str) -> String {
    match m.to_lowercase().as_str() {
        "super" | "meta" | "win" | "leftmeta" => "logo".to_string(),
        other => other.to_string(),
    }
}

/// Normalize modifier names for dotool's `key` command.
fn dotool_modifier(m: &str) -> &str {
    match m {
        "control" | "leftctrl" | "lctrl" => "ctrl",
        "logo" | "win" | "leftmeta" | "lmeta" => "super",
        "leftshift" | "lshift" => "shift",
        "leftalt" | "lalt" => "alt",
        other => other,
    }
}

/// Normalize key names for dotool's `key` command (Linux input event names).
fn dotool_key(k: &str) -> &str {
    match k {
        "return" => "enter",
        "ins" => "insert",
        "del" => "delete",
        "escape" => "esc",
        other => other,
    }
}

impl ParsedKeystroke {
    /// Parse a keystroke string like "ctrl+v" or "shift+insert"
    fn parse(s: &str) -> Result<Self, String> {
        let parts: Vec<&str> = s.split('+').map(|p| p.trim()).collect();

        if parts.is_empty() || parts.iter().any(|p| p.is_empty()) {
            return Err("Invalid keystroke format".to_string());
        }

        if parts.len() == 1 {
            // Just a key, no modifiers
            return Ok(Self {
                modifiers: vec![],
                key: parts[0].to_lowercase(),
            });
        }

        // Last part is the key, rest are modifiers
        let key = parts.last().unwrap().to_lowercase();
        let modifiers: Vec<String> = parts[..parts.len() - 1]
            .iter()
            .map(|s| s.to_lowercase())
            .collect();

        Ok(Self { modifiers, key })
    }

    /// Parse `s`, falling back to `fallback` (which must be valid) with a
    /// warning naming `setting` when `s` is malformed.
    fn parse_or(s: &str, fallback: &str, setting: &str) -> Self {
        Self::parse(s).unwrap_or_else(|e| {
            tracing::warn!("Invalid {} '{}': {}, using {}", setting, s, e, fallback);
            Self::parse(fallback).expect("fallback keystroke is valid")
        })
    }

    /// Convert to wtype arguments
    /// e.g., "ctrl+v" -> ["-M", "ctrl", "-k", "v", "-m", "ctrl"]
    fn to_wtype_args(&self) -> Vec<String> {
        let mut args = Vec::new();

        // Press modifiers
        for modifier in &self.modifiers {
            args.push("-M".to_string());
            args.push(wtype_modifier(modifier));
        }

        // Tap the key
        args.push("-k".to_string());
        args.push(self.key.clone());

        // Release modifiers (reverse order)
        for modifier in self.modifiers.iter().rev() {
            args.push("-m".to_string());
            args.push(wtype_modifier(modifier));
        }

        args
    }

    /// Convert to eitype arguments with an inter-event delay.
    /// e.g., "ctrl+v" with 10ms -> ["-d", "10", "-M", "ctrl", "-k", "v"]
    fn to_eitype_args(&self, delay_ms: u32) -> Vec<String> {
        let mut args = Vec::new();

        if delay_ms > 0 {
            args.push("-d".to_string());
            args.push(delay_ms.to_string());
        }

        // Press modifiers
        for modifier in &self.modifiers {
            args.push("-M".to_string());
            args.push(modifier.clone());
        }

        // Tap the key
        args.push("-k".to_string());
        args.push(self.key.clone());

        args
    }

    /// Convert to dotool stdin commands (e.g. `key ctrl+v\n`).
    fn to_dotool_commands(&self, delay_ms: u32) -> String {
        let mut commands = String::new();
        if delay_ms > 0 {
            commands.push_str(&format!("keydelay {}\n", delay_ms));
            commands.push_str(&format!("keyhold {}\n", delay_ms));
        }
        commands.push_str("key ");
        for modifier in &self.modifiers {
            commands.push_str(dotool_modifier(modifier));
            commands.push('+');
        }
        commands.push_str(dotool_key(&self.key));
        commands.push('\n');
        commands
    }

    /// Convert to ydotool key arguments using evdev codes
    /// e.g., "ctrl+v" -> ["29:1", "47:1", "47:0", "29:0"]
    fn to_ydotool_args(&self) -> Result<Vec<String>, String> {
        let mut args = Vec::new();

        // Get evdev codes for modifiers
        let modifier_codes: Vec<u16> = self
            .modifiers
            .iter()
            .map(|m| key_name_to_evdev(m))
            .collect::<Result<Vec<_>, _>>()?;

        // Get evdev code for main key
        let key_code = key_name_to_evdev(&self.key)?;

        // Press modifiers
        for code in &modifier_codes {
            args.push(format!("{}:1", code));
        }

        // Press and release the key
        args.push(format!("{}:1", key_code));
        args.push(format!("{}:0", key_code));

        // Release modifiers (reverse order)
        for code in modifier_codes.iter().rev() {
            args.push(format!("{}:0", code));
        }

        Ok(args)
    }
}

impl std::fmt::Display for ParsedKeystroke {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for modifier in &self.modifiers {
            write!(f, "{}+", modifier)?;
        }
        f.write_str(&self.key)
    }
}

/// Which keystroke paste mode sends.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PasteKeystroke {
    /// One keystroke everywhere: an explicit `paste_keys` with no
    /// `paste_keys_terminal`.
    Fixed(ParsedKeystroke),
    /// `terminal` when the focused window is a terminal, `default` otherwise
    /// or when that can't be determined.
    TerminalAware {
        default: ParsedKeystroke,
        terminal: ParsedKeystroke,
    },
}

impl PasteKeystroke {
    /// Resolve `[output] paste_keys` and `paste_keys_terminal`.
    ///
    /// - unset or `"auto"`: ctrl+v, and `paste_keys_terminal` (default
    ///   ctrl+shift+v) in terminals
    /// - explicit keys alone: those keys everywhere, as before `auto` existed
    /// - explicit keys plus `paste_keys_terminal`: the first outside
    ///   terminals, the second inside them
    fn resolve(paste_keys: Option<&str>, paste_keys_terminal: Option<&str>) -> Self {
        let paste_keys = paste_keys.map(str::trim).filter(|k| !k.is_empty());
        let terminal_keys = paste_keys_terminal
            .map(str::trim)
            .filter(|k| !k.is_empty() && !k.eq_ignore_ascii_case(PASTE_KEYS_AUTO));
        let terminal = || {
            ParsedKeystroke::parse_or(
                terminal_keys.unwrap_or(AUTO_TERMINAL_KEYS),
                AUTO_TERMINAL_KEYS,
                "paste_keys_terminal",
            )
        };

        match paste_keys {
            Some(keys) if !keys.eq_ignore_ascii_case(PASTE_KEYS_AUTO) => {
                let default = ParsedKeystroke::parse_or(keys, AUTO_DEFAULT_KEYS, "paste_keys");
                if terminal_keys.is_some() {
                    Self::TerminalAware {
                        default,
                        terminal: terminal(),
                    }
                } else {
                    Self::Fixed(default)
                }
            }
            _ => Self::TerminalAware {
                default: ParsedKeystroke::parse(AUTO_DEFAULT_KEYS).unwrap(),
                terminal: terminal(),
            },
        }
    }

    /// Pick the keystroke for a window whose terminal-ness is `is_terminal`
    /// (`None` when unknown).
    fn select(&self, is_terminal: Option<bool>) -> &ParsedKeystroke {
        match self {
            Self::Fixed(keystroke) => keystroke,
            Self::TerminalAware { terminal, .. } if is_terminal == Some(true) => terminal,
            Self::TerminalAware { default, .. } => default,
        }
    }
}

/// Convert a key name to its evdev code
fn key_name_to_evdev(name: &str) -> Result<u16, String> {
    match name.to_lowercase().as_str() {
        // Modifiers
        "ctrl" | "control" | "leftctrl" => Ok(29), // KEY_LEFTCTRL
        "rightctrl" => Ok(97),                     // KEY_RIGHTCTRL
        "shift" | "leftshift" => Ok(42),           // KEY_LEFTSHIFT
        "rightshift" => Ok(54),                    // KEY_RIGHTSHIFT
        "alt" | "leftalt" => Ok(56),               // KEY_LEFTALT
        "rightalt" | "altgr" => Ok(100),           // KEY_RIGHTALT
        "super" | "meta" | "leftmeta" | "win" => Ok(125), // KEY_LEFTMETA

        // Common keys
        "v" => Ok(47),                // KEY_V
        "insert" | "ins" => Ok(110),  // KEY_INSERT
        "enter" | "return" => Ok(28), // KEY_ENTER

        // Letters (for completeness)
        "a" => Ok(30),
        "b" => Ok(48),
        "c" => Ok(46),
        "d" => Ok(32),
        "e" => Ok(18),
        "f" => Ok(33),
        "g" => Ok(34),
        "h" => Ok(35),
        "i" => Ok(23),
        "j" => Ok(36),
        "k" => Ok(37),
        "l" => Ok(38),
        "m" => Ok(50),
        "n" => Ok(49),
        "o" => Ok(24),
        "p" => Ok(25),
        "q" => Ok(16),
        "r" => Ok(19),
        "s" => Ok(31),
        "t" => Ok(20),
        "u" => Ok(22),
        "w" => Ok(17),
        "x" => Ok(45),
        "y" => Ok(21),
        "z" => Ok(44),

        other => Err(format!("Unknown key: {}", other)),
    }
}

/// Paste-based text output (clipboard + paste keystroke)
pub struct PasteOutput {
    /// Whether to send Enter key after output
    auto_submit: bool,
    /// Text to append after transcription (before auto_submit)
    append_text: Option<String>,
    /// Paste keystroke, fixed or chosen per focused window
    keystroke: PasteKeystroke,
    /// Delay between key events in milliseconds
    type_delay_ms: u32,
    /// Delay before pasting (after clipboard copy) in milliseconds
    pre_type_delay_ms: u32,
    /// Whether to restore clipboard content after paste
    restore_clipboard: bool,
    /// Delay after paste before restoring clipboard (milliseconds)
    restore_clipboard_delay_ms: u32,
    /// Order in which keystroke-capable drivers (wtype/eitype/ydotool) are
    /// tried for the paste keystroke and the auto-submit Enter. Derived from
    /// `[output] driver_order`; see [`resolve_keystroke_driver_order`].
    driver_order: Vec<OutputDriver>,
    /// The `hyprland` driver: Hyprland's own dispatcher via hyprctl.
    hyprland: HyprlandDispatch,
    /// Opt-in original-window check for Hyprland paste (#1153). When enabled,
    /// paste only dispatches through Hyprland's native shortcut path if the
    /// window active at recording start is still active and physical
    /// modifiers are released; otherwise the text stays on the clipboard and
    /// no keystroke is sent.
    hyprland_require_original_window: bool,
    /// Hyprland window address captured when recording started.
    original_hyprland_window: Option<String>,
    #[cfg(test)]
    modifiers_released_override: Option<bool>,
    #[cfg(test)]
    clipboard_sink: Option<std::sync::Arc<std::sync::Mutex<Vec<String>>>>,
}

impl PasteOutput {
    /// Create a new paste output
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        auto_submit: bool,
        append_text: Option<String>,
        paste_keys: Option<String>,
        paste_keys_terminal: Option<String>,
        driver_order: Option<Vec<OutputDriver>>,
        type_delay_ms: u32,
        pre_type_delay_ms: u32,
        restore_clipboard: bool,
        restore_clipboard_delay_ms: u32,
    ) -> Self {
        let keystroke =
            PasteKeystroke::resolve(paste_keys.as_deref(), paste_keys_terminal.as_deref());

        tracing::debug!("Paste keystroke configured: {:?}", keystroke);

        let driver_order = resolve_keystroke_driver_order(driver_order.as_deref());
        tracing::debug!("Paste keystroke driver order: {:?}", driver_order);

        Self {
            auto_submit,
            append_text,
            keystroke,
            type_delay_ms,
            pre_type_delay_ms,
            restore_clipboard,
            restore_clipboard_delay_ms,
            driver_order,
            hyprland: HyprlandDispatch::default(),
            hyprland_require_original_window: false,
            original_hyprland_window: None,
            #[cfg(test)]
            modifiers_released_override: None,
            #[cfg(test)]
            clipboard_sink: None,
        }
    }

    /// Enable or disable the opt-in Hyprland original-window paste guard
    /// (#1153), supplying the Hyprland window address captured at recording
    /// start (if any).
    pub fn with_hyprland_original_window(
        mut self,
        required: bool,
        original_window: Option<String>,
    ) -> Self {
        self.hyprland_require_original_window = required;
        self.original_hyprland_window = original_window;
        self
    }

    #[cfg(test)]
    fn with_hyprland(mut self, hyprland: HyprlandDispatch) -> Self {
        self.hyprland = hyprland;
        self
    }

    #[cfg(test)]
    fn with_modifiers_released(mut self, released: bool) -> Self {
        self.modifiers_released_override = Some(released);
        self
    }

    #[cfg(test)]
    fn with_clipboard_sink(mut self, sink: std::sync::Arc<std::sync::Mutex<Vec<String>>>) -> Self {
        self.clipboard_sink = Some(sink);
        self
    }

    /// Whether physical modifier keys are released right now. On Linux with
    /// `/dev/input` readable, snapshots `EVIOCGKEY`; without `/dev/input`
    /// access, degrades gracefully to `true` (matching `ModifierGuard`).
    fn physical_modifiers_released(&self) -> bool {
        #[cfg(test)]
        if let Some(released) = self.modifiers_released_override {
            return released;
        }
        #[cfg(target_os = "linux")]
        {
            let mut guard = super::modifier_guard::ModifierGuard::new();
            let held = guard.any_modifier_held();
            super::modifier_guard::close_in_background(guard);
            !held
        }
        #[cfg(not(target_os = "linux"))]
        {
            true
        }
    }

    /// Check all pre-conditions for the opt-in Hyprland original-window paste
    /// guard: Hyprland available, original window captured and still active,
    /// and physical modifiers released.
    async fn check_hyprland_original_window(&self) -> Result<&str, OutputError> {
        if !self.hyprland.is_available() {
            return Err(OutputError::PasteGuarded(
                "Hyprland paste guard is unavailable in this session".to_string(),
            ));
        }
        let Some(expected) = self.original_hyprland_window.as_deref() else {
            return Err(OutputError::PasteGuarded(
                "original Hyprland window could not be verified at recording start".to_string(),
            ));
        };
        self.hyprland.verify_active_window(expected).await?;
        if !self.physical_modifiers_released() {
            return Err(OutputError::PasteGuarded(
                "physical modifier key is still held".to_string(),
            ));
        }
        Ok(expected)
    }

    /// Copy text to clipboard, dispatching by session type.
    ///
    /// Wayland sessions use `wl-copy` (with `--sensitive` when supported, #749);
    /// X11 sessions use `xclip` (preferred) or `xsel` (fallback). Without this
    /// dispatch, X11 users see voxtype silently no-op on the clipboard
    /// (GitHub #346).
    async fn copy_to_clipboard(&self, text: &str) -> Result<(), OutputError> {
        #[cfg(test)]
        if let Some(ref sink) = self.clipboard_sink {
            sink.lock().unwrap().push(text.to_string());
            return Ok(());
        }

        if detect() == DisplaySession::X11 {
            return copy_to_x11_clipboard(text.as_bytes()).await;
        }

        super::clipboard::copy_text_wl_copy(text).await
    }

    /// Check if wtype is available
    async fn is_wtype_available(&self) -> bool {
        // Check if wtype exists
        let wtype_installed = super::on_path("wtype");

        if !wtype_installed {
            return false;
        }

        // Check if we're on Wayland
        std::env::var("WAYLAND_DISPLAY").is_ok()
    }

    /// Check if eitype is available
    async fn is_eitype_available(&self) -> bool {
        super::on_path("eitype")
    }

    /// Check if dotool (or dotoolc with a live dotoold FIFO) is available
    async fn is_dotool_available(&self) -> bool {
        super::on_path("dotool")
            || (super::dotool::DotoolOutput::live_daemon_pipe_path().is_some()
                && super::on_path("dotoolc"))
    }

    /// Check if ydotool is available (installed and daemon running)
    async fn is_ydotool_available(&self) -> bool {
        // Check if ydotool exists
        let ydotool_installed = super::on_path("ydotool");

        if !ydotool_installed {
            return false;
        }

        // Check if ydotoold is running by trying a no-op, bounded by a short
        // timeout so a stuck ydotoold socket cannot wedge the daemon in
        // transcribing forever (#760).
        let mut cmd = Command::new("ydotool");
        if let Some(socket) = find_ydotool_socket() {
            cmd.env("YDOTOOL_SOCKET", socket);
        }
        cmd.args(["type", ""])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        match tokio::time::timeout(std::time::Duration::from_secs(1), cmd.status()).await {
            Ok(Ok(status)) => status.success(),
            Ok(Err(_)) => false,
            Err(_) => {
                tracing::warn!("ydotool availability probe timed out after 1s");
                false
            }
        }
    }

    /// Simulate paste keystroke using wtype
    async fn simulate_paste_wtype(&self, keystroke: &ParsedKeystroke) -> Result<(), OutputError> {
        let args = keystroke.to_wtype_args();
        tracing::debug!("Running: wtype {}", args.join(" "));

        let output = Command::new("wtype")
            .args(&args)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .await
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    OutputError::WtypeNotFound
                } else {
                    OutputError::CtrlVFailed(e.to_string())
                }
            })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(OutputError::CtrlVFailed(format!(
                "wtype failed: {}",
                stderr
            )));
        }

        Ok(())
    }

    /// Simulate paste keystroke using eitype
    async fn simulate_paste_eitype(&self, keystroke: &ParsedKeystroke) -> Result<(), OutputError> {
        let delay_ms = self.type_delay_ms.max(EITYPE_MIN_PASTE_DELAY_MS);
        let args = keystroke.to_eitype_args(delay_ms);
        tracing::debug!("Running: eitype {}", args.join(" "));

        let output = Command::new("eitype")
            .args(&args)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .await
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    OutputError::EitypeNotFound
                } else {
                    OutputError::CtrlVFailed(e.to_string())
                }
            })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(OutputError::CtrlVFailed(format!(
                "eitype failed: {}",
                stderr
            )));
        }

        Ok(())
    }

    /// Execute a dotool command script, preferring dotoolc when dotoold is live.
    async fn run_dotool_commands(&self, commands: &str) -> Result<(), OutputError> {
        let daemon_pipe = super::dotool::DotoolOutput::live_daemon_pipe_path()
            .filter(|_| super::on_path("dotoolc"));
        let binary = if daemon_pipe.is_some() {
            "dotoolc"
        } else {
            "dotool"
        };

        let mut cmd = Command::new(binary);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        if let Some(ref pipe) = daemon_pipe {
            cmd.env("DOTOOL_PIPE", pipe);
        }

        let mut child = cmd.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                OutputError::DotoolNotFound
            } else {
                OutputError::CtrlVFailed(format!("Failed to spawn {}: {}", binary, e))
            }
        })?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(commands.as_bytes()).await.map_err(|e| {
                OutputError::CtrlVFailed(format!("Failed to write to {} stdin: {}", binary, e))
            })?;
            drop(stdin);
        }

        let output = child.wait_with_output().await.map_err(|e| {
            OutputError::CtrlVFailed(format!("Failed to wait for {}: {}", binary, e))
        })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(OutputError::CtrlVFailed(format!(
                "{} failed: {}",
                binary, stderr
            )));
        }

        Ok(())
    }

    /// Simulate paste keystroke using dotool / dotoolc
    async fn simulate_paste_dotool(&self, keystroke: &ParsedKeystroke) -> Result<(), OutputError> {
        let commands = keystroke.to_dotool_commands(self.type_delay_ms);
        tracing::debug!(
            "Running dotool paste: {}",
            commands.trim().replace('\n', "; ")
        );
        self.run_dotool_commands(&commands).await
    }

    /// Simulate paste keystroke using ydotool
    async fn simulate_paste_ydotool(&self, keystroke: &ParsedKeystroke) -> Result<(), OutputError> {
        let args = keystroke.to_ydotool_args().map_err(|e| {
            OutputError::CtrlVFailed(format!("Cannot convert keystroke for ydotool: {}", e))
        })?;

        tracing::debug!(
            "Running: ydotool key {}, {}ms",
            args.join(" "),
            self.type_delay_ms
        );

        let mut cmd = Command::new("ydotool");
        if let Some(socket) = find_ydotool_socket() {
            cmd.env("YDOTOOL_SOCKET", socket);
        }
        cmd.arg("key");

        // Only add delay parameter if configured
        if self.type_delay_ms > 0 {
            cmd.arg("-d").arg(self.type_delay_ms.to_string());
        }

        let output = cmd
            .args(&args)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .await
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    OutputError::YdotoolNotFound
                } else {
                    OutputError::CtrlVFailed(e.to_string())
                }
            })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);

            // Check for common errors
            if stderr.contains("socket") || stderr.contains("connect") || stderr.contains("daemon")
            {
                return Err(OutputError::YdotoolNotRunning);
            }

            return Err(OutputError::CtrlVFailed(stderr.to_string()));
        }

        Ok(())
    }

    /// Simulate paste keystroke, trying each driver in `self.driver_order`
    /// (derived from `[output] driver_order`, defaulting to
    /// wtype -> eitype -> dotool -> ydotool) until one succeeds.
    async fn simulate_paste_keystroke(
        &self,
        keystroke: &ParsedKeystroke,
    ) -> Result<(), OutputError> {
        let mut tried = Vec::new();

        for driver in &self.driver_order {
            let (available, name) = match driver {
                OutputDriver::Wtype => (self.is_wtype_available().await, "wtype"),
                OutputDriver::Eitype => (self.is_eitype_available().await, "eitype"),
                OutputDriver::Dotool => (self.is_dotool_available().await, "dotool"),
                OutputDriver::Ydotool => (self.is_ydotool_available().await, "ydotool"),
                OutputDriver::Hyprland => (self.hyprland.is_available(), "hyprland"),
                // driver_order is pre-filtered to the keystroke-capable
                // drivers above; nothing else can reach this loop.
                _ => continue,
            };

            if !available {
                continue;
            }
            tried.push(name);

            let result = match driver {
                OutputDriver::Wtype => self.simulate_paste_wtype(keystroke).await,
                OutputDriver::Eitype => self.simulate_paste_eitype(keystroke).await,
                OutputDriver::Dotool => self.simulate_paste_dotool(keystroke).await,
                OutputDriver::Ydotool => self.simulate_paste_ydotool(keystroke).await,
                OutputDriver::Hyprland => {
                    self.hyprland
                        .send_shortcut(&keystroke.modifiers, &keystroke.key)
                        .await
                }
                _ => unreachable!(),
            };

            match result {
                Ok(()) => {
                    tracing::debug!("Paste keystroke sent via {}", name);
                    return Ok(());
                }
                Err(e) => {
                    tracing::debug!("{} paste failed: {}", name, e);
                }
            }
        }

        Err(OutputError::CtrlVFailed(format!(
            "No keystroke tool available (tried {})",
            if tried.is_empty() {
                "none".to_string()
            } else {
                tried.join(", ")
            }
        )))
    }

    /// Send Enter key after paste, trying the same driver order as the paste
    /// keystroke itself.
    async fn send_enter(&self) -> Result<(), OutputError> {
        for driver in &self.driver_order {
            let available = match driver {
                OutputDriver::Wtype => self.is_wtype_available().await,
                OutputDriver::Eitype => self.is_eitype_available().await,
                OutputDriver::Dotool => self.is_dotool_available().await,
                OutputDriver::Ydotool => self.is_ydotool_available().await,
                OutputDriver::Hyprland => self.hyprland.is_available(),
                _ => continue,
            };
            if !available {
                continue;
            }

            if *driver == OutputDriver::Hyprland {
                match self.hyprland.send_shortcut(&[], "return").await {
                    Ok(()) => return Ok(()),
                    Err(e) => {
                        tracing::debug!("hyprland Enter failed: {}", e);
                        continue;
                    }
                }
            }

            if *driver == OutputDriver::Dotool {
                match self.run_dotool_commands("key enter\n").await {
                    Ok(()) => return Ok(()),
                    Err(e) => {
                        tracing::debug!("dotool Enter failed: {}", e);
                        continue;
                    }
                }
            }

            let output = match driver {
                OutputDriver::Wtype => {
                    Command::new("wtype")
                        .args(["-k", "Return"])
                        .stdout(Stdio::null())
                        .stderr(Stdio::piped())
                        .output()
                        .await
                }
                OutputDriver::Eitype => {
                    Command::new("eitype")
                        .args(["-k", "return"])
                        .stdout(Stdio::null())
                        .stderr(Stdio::piped())
                        .output()
                        .await
                }
                OutputDriver::Ydotool => {
                    let mut cmd = Command::new("ydotool");
                    if let Some(socket) = find_ydotool_socket() {
                        cmd.env("YDOTOOL_SOCKET", socket);
                    }
                    cmd.args(["key", "28:1", "28:0"])
                        .stdout(Stdio::null())
                        .stderr(Stdio::piped())
                        .output()
                        .await
                }
                _ => continue,
            };

            if let Ok(out) = output {
                if out.status.success() {
                    return Ok(());
                }
            }
        }

        // Best effort - don't fail the whole operation for Enter
        tracing::warn!("Failed to send Enter key");
        Ok(())
    }
}

#[async_trait::async_trait]
impl TextOutput for PasteOutput {
    async fn output(&self, text: &str) -> Result<(), OutputError> {
        if text.is_empty() {
            return Ok(());
        }

        // Prepare text with optional append
        let text_to_paste = if let Some(ref append) = self.append_text {
            format!("{}{}", text, append)
        } else {
            text.to_string()
        };

        // Opt-in Hyprland original-window guard (#1153): before touching
        // clipboard restoration or sending any shortcut, confirm the original
        // Hyprland window is still active and physical modifiers are released.
        // If not, leave the transcript on the clipboard and stop without
        // changing focus or trying alternate keystroke drivers.
        let guarded_window: Option<&str> = if self.hyprland_require_original_window {
            match self.check_hyprland_original_window().await {
                Ok(address) => Some(address),
                Err(guard_err) => {
                    self.copy_to_clipboard(&text_to_paste).await?;
                    return Err(guard_err);
                }
            }
        } else {
            None
        };

        // Save the clipboard first, so the restore can put it back. A
        // restore still pending from the previous paste is settled before
        // the read: otherwise this paste would save that paste's
        // transcript as the "original".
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

        // Step 1: Copy to clipboard
        let copy_started = std::time::Instant::now();
        // On Linux Wayland when we have a saved clipboard to restore, own the
        // Wayland data-control source directly so we can detect whether the
        // focused app actually requested the clipboard after the paste
        // keystroke.
        #[cfg(target_os = "linux")]
        let wayland_offer =
            if matches!(snapshot, Snapshot::Saved(_)) && detect() == DisplaySession::Wayland {
                match super::wayland_clipboard::WaylandPasteOffer::start(&text_to_paste) {
                    Ok(offer) => Some(offer),
                    Err(e) => {
                        tracing::debug!(
                            "Wayland data-control offer unavailable ({}), falling back to wl-copy",
                            e
                        );
                        self.copy_to_clipboard(&text_to_paste).await?;
                        None
                    }
                }
            } else {
                self.copy_to_clipboard(&text_to_paste).await?;
                None
            };
        #[cfg(not(target_os = "linux"))]
        self.copy_to_clipboard(&text_to_paste).await?;

        // Pre-paste delay to ensure clipboard is set before pasting.
        // Callers pass `OutputConfig::effective_paste_delay_ms()` (default
        // 20ms when unset, 0ms when explicitly configured as 0).
        let delay = self.pre_type_delay_ms;
        tracing::debug!(
            copy_ms = copy_started.elapsed().as_millis() as u64,
            delay_ms = delay,
            "paste: clipboard set, waiting before the keystroke"
        );
        let pre_paste_delay = async move {
            if delay > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(delay as u64)).await;
            }
        };

        // Step 2: Pick and simulate the paste keystroke. The focused-window
        // query runs during the pre-paste delay, so it costs no extra time.
        let keystroke = match &self.keystroke {
            PasteKeystroke::Fixed(keystroke) => {
                pre_paste_delay.await;
                keystroke
            }
            terminal_aware => {
                let (is_terminal, ()) = tokio::join!(
                    super::active_window::focused_window_is_terminal(),
                    pre_paste_delay
                );
                terminal_aware.select(is_terminal)
            }
        };

        // Snapshot paste reads that happened before the keystroke so
        // background clipboard watchers don't masquerade as a real paste.
        #[cfg(target_os = "linux")]
        let sends_before_paste = wayland_offer
            .as_ref()
            .map(|o| o.text_send_count())
            .unwrap_or(0);

        if let Some(expected_window) = guarded_window {
            // Recheck physical modifiers and active Hyprland window identity
            // right inside the Hyprland shortcut action before dispatching.
            let guarded_result = if !self.physical_modifiers_released() {
                Err(OutputError::PasteGuarded(
                    "physical modifier key is still held".to_string(),
                ))
            } else {
                self.hyprland
                    .send_shortcut_if_window_active(
                        expected_window,
                        &keystroke.modifiers,
                        &keystroke.key,
                    )
                    .await
            };
            #[cfg(target_os = "linux")]
            if let Err(guard_err) = guarded_result {
                // If an ephemeral Wayland data-control offer was serving the
                // clipboard for restore_clipboard, drop it and persist the
                // transcript via the regular clipboard copy; skip restore so
                // the old clipboard cannot overwrite the dictation.
                if wayland_offer.is_some() {
                    drop(wayland_offer);
                    self.copy_to_clipboard(&text_to_paste).await?;
                }
                return Err(guard_err);
            }
            #[cfg(not(target_os = "linux"))]
            guarded_result?;
        } else {
            self.simulate_paste_keystroke(keystroke).await?;
        }

        // Step 3: Verify a client actually read the clipboard after the paste
        // keystroke. If nothing consumed it (e.g. no text box was focused),
        // keep the dictation on the normal clipboard instead of restoring the
        // old clipboard over it.
        #[cfg(target_os = "linux")]
        let mut skip_restore = false;
        #[cfg(target_os = "linux")]
        if let Some(ref offer) = wayland_offer {
            const PASTE_ACK_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);
            match offer
                .wait_for_paste_since(sends_before_paste, PASTE_ACK_TIMEOUT)
                .await
            {
                super::wayland_clipboard::PasteObservation::Consumed => {
                    tracing::debug!("Observed Wayland paste read after keystroke");
                }
                super::wayland_clipboard::PasteObservation::NotConsumed => {
                    drop(wayland_offer);
                    let clipboard =
                        super::clipboard::ClipboardOutput::new(self.append_text.clone());
                    if let Err(error) = clipboard.output(text).await {
                        crate::notification::send(
                            "Voxtype",
                            "Nothing pasted, and copying dictation to the clipboard failed.",
                        )
                        .await;
                        return Err(error);
                    }
                    tracing::info!(
                        "No clipboard read observed after paste keystroke; kept dictation on clipboard"
                    );
                    crate::notification::send(
                        "Voxtype",
                        "Nothing pasted - dictation copied to clipboard.",
                    )
                    .await;
                    return Ok(());
                }
                super::wayland_clipboard::PasteObservation::Cancelled => {
                    tracing::debug!(
                        "Wayland paste offer was replaced by another selection; skipping clipboard restore"
                    );
                    skip_restore = true;
                }
            }
        }

        // Send Enter key if configured. Wait briefly so the target app finishes
        // reading the clipboard selection asynchronously before Return arrives (#862).
        if self.auto_submit {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            if let Some(expected_window) = guarded_window {
                if self.physical_modifiers_released() {
                    if let Err(e) = self
                        .hyprland
                        .send_shortcut_if_window_active(expected_window, &[], "return")
                        .await
                    {
                        tracing::debug!("Skipping guarded Enter after paste: {}", e);
                    }
                } else {
                    tracing::debug!("Skipping guarded Enter after paste: modifier held");
                }
            } else {
                self.send_enter().await?;
            }
        }

        // Put the original back after the delay, without holding the
        // caller: the paste has landed, so the daemon reports success and
        // goes idle now instead of restore_clipboard_delay_ms later (#1079).
        #[cfg(target_os = "linux")]
        let hold_selection: Option<Box<dyn Send + 'static>> =
            wayland_offer.map(|offer| Box::new(offer) as Box<dyn Send + 'static>);
        #[cfg(not(target_os = "linux"))]
        let hold_selection: Option<Box<dyn Send + 'static>> = None;

        #[cfg(target_os = "linux")]
        let should_restore = !skip_restore;
        #[cfg(not(target_os = "linux"))]
        let should_restore = true;

        if should_restore {
            if let Snapshot::Saved(original) = snapshot {
                clipboard_restore::schedule_restore(
                    original,
                    text_to_paste.as_bytes().to_vec(),
                    std::time::Duration::from_millis(self.restore_clipboard_delay_ms as u64),
                    hold_selection,
                );
            }
        }

        tracing::info!(
            "Text pasted via clipboard + {} ({} chars)",
            keystroke,
            text.len()
        );
        Ok(())
    }

    async fn is_available(&self) -> bool {
        #[cfg(test)]
        if self.clipboard_sink.is_some() {
            return true;
        }

        // Probe the appropriate clipboard tool for the active session.
        // Wayland needs wl-copy; X11 needs xclip or xsel.
        let session = detect();
        let clipboard_available = match session {
            DisplaySession::Wayland => super::on_path("wl-copy"),
            DisplaySession::X11 => {
                let xclip_ok = super::on_path("xclip");
                let xsel_ok = super::on_path("xsel");
                xclip_ok || xsel_ok
            }
        };

        if !clipboard_available {
            tracing::debug!(
                "paste mode unavailable: no clipboard tool for {:?} session",
                session
            );
            return false;
        }

        // With the Hyprland original-window guard enabled, PasteOutput handles
        // an unavailable Hyprland guard itself by leaving the transcript on
        // the clipboard with a copied outcome instead of skipping paste or
        // falling through to alternate keystroke drivers.
        if self.hyprland_require_original_window {
            return true;
        }

        // One keystroke tool is enough. Stop at the first that works, and
        // try ydotool last: its probe runs the binary against its daemon.
        let tool = if self.is_wtype_available().await {
            "wtype"
        } else if self.is_eitype_available().await {
            "eitype"
        } else if self.driver_order.contains(&OutputDriver::Hyprland)
            && self.hyprland.is_available()
        {
            "hyprland"
        } else if self.is_dotool_available().await {
            "dotool"
        } else if self.is_ydotool_available().await {
            "ydotool"
        } else {
            tracing::debug!(
                "paste mode unavailable: no keystroke tool available \
                (wtype needs WAYLAND_DISPLAY, eitype needs libei, dotool needs uinput, ydotool needs daemon running)"
            );
            return false;
        };

        tracing::debug!("paste mode available (keystrokes via {})", tool);
        true
    }

    fn name(&self) -> &'static str {
        "paste (clipboard + keystroke)"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_new_stores_restore_clipboard_fields() {
        let output = PasteOutput::new(false, None, None, None, None, 10, 100, true, 300);
        assert!(output.restore_clipboard);
        assert_eq!(output.restore_clipboard_delay_ms, 300);
    }

    #[test]
    fn test_new_defaults_restore_clipboard_disabled() {
        let output = PasteOutput::new(false, None, None, None, None, 10, 100, false, 200);
        assert!(!output.restore_clipboard);
        assert_eq!(output.restore_clipboard_delay_ms, 200);
    }

    #[test]
    fn test_driver_order_defaults_to_wtype_eitype_dotool_ydotool() {
        let output = PasteOutput::new(false, None, None, None, None, 10, 100, false, 200);
        assert_eq!(
            output.driver_order,
            vec![
                OutputDriver::Wtype,
                OutputDriver::Eitype,
                OutputDriver::Dotool,
                OutputDriver::Ydotool,
            ]
        );
    }

    #[test]
    fn test_driver_order_honours_config_override() {
        // #750: ydotool sends real evdev keycodes and survives XWayland/RDP
        // keycode remapping that breaks wtype; a user who puts it first in
        // driver_order must have paste mode actually try it first.
        let output = PasteOutput::new(
            false,
            None,
            None,
            None,
            Some(vec![OutputDriver::Ydotool, OutputDriver::Wtype]),
            10,
            100,
            false,
            200,
        );
        assert_eq!(
            output.driver_order,
            vec![OutputDriver::Ydotool, OutputDriver::Wtype]
        );
    }

    #[test]
    fn test_driver_order_honours_dotool_in_paste_mode() {
        let output = PasteOutput::new(
            false,
            None,
            None,
            None,
            Some(vec![OutputDriver::Dotool, OutputDriver::Clipboard]),
            10,
            100,
            false,
            200,
        );
        assert_eq!(output.driver_order, vec![OutputDriver::Dotool]);
    }

    #[test]
    fn test_driver_order_falls_back_when_config_has_no_keystroke_driver() {
        // A driver_order of clipboard-only drivers names nothing paste mode
        // can use for the keystroke step, so it must fall back to the default
        // rather than trying nothing.
        let output = PasteOutput::new(
            false,
            None,
            None,
            None,
            Some(vec![OutputDriver::Clipboard, OutputDriver::Xclip]),
            10,
            100,
            false,
            200,
        );
        assert_eq!(
            output.driver_order,
            vec![
                OutputDriver::Wtype,
                OutputDriver::Eitype,
                OutputDriver::Dotool,
                OutputDriver::Ydotool,
            ]
        );
    }

    fn keys(s: &str) -> ParsedKeystroke {
        ParsedKeystroke::parse(s).unwrap()
    }

    /// #938: hyprland is opt-in, never in the default order.
    #[test]
    fn hyprland_is_never_a_default_paste_driver() {
        assert!(!resolve_keystroke_driver_order(None).contains(&OutputDriver::Hyprland));
    }

    #[test]
    fn hyprland_first_keeps_the_named_fallbacks() {
        assert_eq!(
            resolve_keystroke_driver_order(Some(&[
                OutputDriver::Hyprland,
                OutputDriver::Ydotool,
                OutputDriver::Clipboard,
            ])),
            vec![OutputDriver::Hyprland, OutputDriver::Ydotool]
        );
    }

    /// `driver_order = ["hyprland"]` must still paste outside Hyprland, so
    /// the default keystroke chain follows it.
    #[test]
    fn hyprland_alone_falls_back_to_the_default_chain() {
        assert_eq!(
            resolve_keystroke_driver_order(Some(&[OutputDriver::Hyprland])),
            vec![
                OutputDriver::Hyprland,
                OutputDriver::Wtype,
                OutputDriver::Eitype,
                OutputDriver::Dotool,
                OutputDriver::Ydotool,
            ]
        );
    }

    #[test]
    fn dotool_commands_format_paste_chords_and_delays() {
        assert_eq!(keys("ctrl+v").to_dotool_commands(0), "key ctrl+v\n");
        assert_eq!(
            keys("ctrl+shift+v").to_dotool_commands(30),
            "keydelay 30\nkeyhold 30\nkey ctrl+shift+v\n"
        );
        assert_eq!(
            keys("logo+return").to_dotool_commands(0),
            "key super+enter\n"
        );
        assert_eq!(
            keys("shift+ins").to_dotool_commands(0),
            "key shift+insert\n"
        );
    }

    #[test]
    fn eitype_paste_args_include_inter_event_delay() {
        assert_eq!(
            keys("ctrl+shift+v").to_eitype_args(EITYPE_MIN_PASTE_DELAY_MS),
            vec!["-d", "10", "-M", "ctrl", "-M", "shift", "-k", "v"]
        );
        assert_eq!(
            keys("ctrl+v").to_eitype_args(30),
            vec!["-d", "30", "-M", "ctrl", "-k", "v"]
        );
    }

    #[test]
    fn unset_paste_keys_is_terminal_aware() {
        let keystroke = PasteKeystroke::resolve(None, None);
        assert_eq!(
            keystroke,
            PasteKeystroke::TerminalAware {
                default: keys("ctrl+v"),
                terminal: keys("ctrl+shift+v"),
            }
        );
        assert_eq!(keystroke.select(Some(true)), &keys("ctrl+shift+v"));
        assert_eq!(keystroke.select(Some(false)), &keys("ctrl+v"));
        // Unknown compositor or failed query: same as before auto existed.
        assert_eq!(keystroke.select(None), &keys("ctrl+v"));
    }

    #[test]
    fn auto_is_case_insensitive_and_honours_paste_keys_terminal() {
        let keystroke = PasteKeystroke::resolve(Some(" AUTO "), Some("shift+insert"));
        assert_eq!(keystroke.select(Some(true)), &keys("shift+insert"));
        assert_eq!(keystroke.select(Some(false)), &keys("ctrl+v"));
    }

    #[test]
    fn explicit_paste_keys_stays_fixed_everywhere() {
        let keystroke = PasteKeystroke::resolve(Some("shift+insert"), None);
        assert_eq!(keystroke, PasteKeystroke::Fixed(keys("shift+insert")));
        assert_eq!(keystroke.select(Some(true)), &keys("shift+insert"));
        assert_eq!(keystroke.select(Some(false)), &keys("shift+insert"));
        assert_eq!(keystroke.select(None), &keys("shift+insert"));
    }

    #[test]
    fn explicit_paste_keys_with_terminal_keys_is_terminal_aware() {
        let keystroke = PasteKeystroke::resolve(Some("super+v"), Some("ctrl+shift+v"));
        assert_eq!(keystroke.select(Some(true)), &keys("ctrl+shift+v"));
        assert_eq!(keystroke.select(Some(false)), &keys("super+v"));
        assert_eq!(keystroke.select(None), &keys("super+v"));
    }

    #[test]
    fn empty_or_auto_terminal_keys_mean_the_default() {
        for terminal in ["", "auto"] {
            assert_eq!(
                PasteKeystroke::resolve(Some("shift+insert"), Some(terminal)),
                PasteKeystroke::Fixed(keys("shift+insert"))
            );
            assert_eq!(
                PasteKeystroke::resolve(None, Some(terminal)).select(Some(true)),
                &keys("ctrl+shift+v")
            );
        }
    }

    #[test]
    fn invalid_keys_fall_back() {
        assert_eq!(
            PasteKeystroke::resolve(Some("ctrl+"), None),
            PasteKeystroke::Fixed(keys("ctrl+v"))
        );
        assert_eq!(
            PasteKeystroke::resolve(None, Some("+v")).select(Some(true)),
            &keys("ctrl+shift+v")
        );
    }

    #[test]
    fn keystroke_displays_as_config_syntax() {
        assert_eq!(keys("Ctrl+Shift+V").to_string(), "ctrl+shift+v");
        assert_eq!(keys("insert").to_string(), "insert");
    }

    #[test]
    fn wtype_args_name_super_logo() {
        // wtype exits with "Invalid modifier name 'super'" otherwise.
        let k = ParsedKeystroke::parse("super+v").unwrap();
        assert_eq!(k.to_wtype_args(), ["-M", "logo", "-k", "v", "-m", "logo"]);
        let k = ParsedKeystroke::parse("ctrl+shift+v").unwrap();
        assert_eq!(
            k.to_wtype_args(),
            ["-M", "ctrl", "-M", "shift", "-k", "v", "-m", "shift", "-m", "ctrl"]
        );
    }

    /// A fake Wayland clipboard and keyboard in a scratch PATH: wl-copy,
    /// wl-paste and wtype are shell scripts over files in `$HOME/clip`, so
    /// the test never touches the real clipboard or types anything.
    /// Linux/Unix-Wayland only: macOS `clipboard_restore::snapshot()` uses `pbpaste`.
    #[cfg(not(target_os = "macos"))]
    mod fake_clipboard {
        use super::*;
        use crate::output::clipboard_restore::{wait_pending, RestoreOutcome};
        use std::path::{Path, PathBuf};
        use std::time::{Duration, Instant};

        const TEST: &str =
            "output::paste::tests::fake_clipboard::paste_restore_follows_the_clipboard_rules";

        fn type_file(dir: &Path, mime: &str) -> PathBuf {
            dir.join(format!("data-{}", mime.replace(['/', ';', '='], "_")))
        }

        fn set_clipboard(dir: &Path, offers: &[(&str, &str)]) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                if entry.file_name().to_string_lossy().starts_with("data-") {
                    std::fs::remove_file(entry.path()).unwrap();
                }
            }
            let types: Vec<&str> = offers.iter().map(|(t, _)| *t).collect();
            std::fs::write(dir.join("types"), types.join("\n")).unwrap();
            for (mime, data) in offers {
                std::fs::write(type_file(dir, mime), data).unwrap();
            }
        }

        fn clipboard(dir: &Path, mime: &str) -> String {
            std::fs::read_to_string(type_file(dir, mime)).unwrap_or_default()
        }

        fn output(delay_ms: u32) -> PasteOutput {
            PasteOutput::new(
                false,
                None,
                Some("ctrl+v".into()),
                None,
                None,
                0,
                1,
                true,
                delay_ms,
            )
        }

        fn install_fakes(home: &Path) {
            let bin = home.join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::create_dir_all(home.join("clip")).unwrap();
            for name in ["sh", "cat", "tr", "sleep", "which", "printf", "rm"] {
                if let Ok(path) = which::which(name) {
                    let _ = std::os::unix::fs::symlink(path, bin.join(name));
                }
            }
            let sh = which::which("sh").unwrap();
            let sh = sh.display();
            let file = r#"f() { printf '%s/clip/data-%s' "$HOME" "$(printf '%s' "$1" | tr '/;=' '___')"; }"#;
            crate::test_support::write_script(
                &bin.join("wl-paste"),
                &format!(
                    "#!{sh}\n{file}\nC=\"$HOME/clip\"\n\
                     if [ -f \"$C/stall\" ]; then sleep 30 & echo $! > \"$C/stall-child\"; wait; exit 0; fi\n\
                     if [ -f \"$C/fail\" ]; then echo 'Failed to connect to a Wayland server' >&2; exit 1; fi\n\
                     if [ ! -s \"$C/types\" ]; then echo 'Nothing is copied' >&2; exit 1; fi\n\
                     if [ \"$1\" = --list-types ]; then cat \"$C/types\"; echo; exit 0; fi\n\
                     cat \"$(f \"$3\")\"\n"
                ),
            );
            crate::test_support::write_script(
                &bin.join("wl-copy"),
                &format!(
                    "#!{sh}\n{file}\nC=\"$HOME/clip\"\n\
                     if [ \"$1\" = --help ]; then printf '\\t    --sensitive\\t\\tHint that the content is sensitive.\\n'; exit 0; fi\n\
                     for x in \"$C\"/data-*; do [ -e \"$x\" ] && rm \"$x\"; done\n\
                     cat > \"$(f \"$2\")\"\nprintf '%s' \"$2\" > \"$C/types\"\n\
                     case \"$2\" in 'text/plain;charset=utf-8') ;; text/*) cat \"$(f \"$2\")\" > \"$(f 'text/plain;charset=utf-8')\";; esac\n\
                     echo \"$*\" >> \"$C/copies\"\n"
                ),
            );
            crate::test_support::write_script(
                &bin.join("wtype"),
                &format!("#!{sh}\necho \"$*\" >> \"$HOME/clip/keys\"\n"),
            );
        }

        #[tokio::test(flavor = "current_thread")]
        async fn paste_restore_follows_the_clipboard_rules() {
            let scratch = tempfile::TempDir::new().unwrap();
            if !crate::test_support::own_process(TEST, |child| {
                install_fakes(scratch.path());
                // Not env_clear(): own_process marks the child through the
                // environment. PATH holds only the fakes.
                child
                    .env_remove("DISPLAY")
                    .env_remove("XDG_RUNTIME_DIR")
                    .env_remove("HYPRLAND_INSTANCE_SIGNATURE")
                    .env_remove("NIRI_SOCKET")
                    .env_remove("SWAYSOCK")
                    .env("HOME", scratch.path())
                    .env("PATH", scratch.path().join("bin"))
                    .env("WAYLAND_DISPLAY", "voxtype-test-no-display");
            }) {
                return;
            }
            let home = PathBuf::from(std::env::var_os("HOME").unwrap());
            let clip = home.join("clip");
            let plain = "text/plain;charset=utf-8";

            // #1079: output returns as soon as the paste lands; the restore
            // runs after it. #1003: the plain-text representation is the one
            // saved, not the HTML listed first.
            set_clipboard(&clip, &[("text/html", "<b>orig</b>"), (plain, "orig")]);
            let started = Instant::now();
            output(400).output("dictated").await.unwrap();
            assert!(
                started.elapsed() < Duration::from_millis(400),
                "{:?}",
                started.elapsed()
            );
            assert_eq!(clipboard(&clip, plain), "dictated");
            assert!(std::fs::read_to_string(clip.join("keys"))
                .unwrap()
                .contains("-k v"));
            assert_eq!(wait_pending().await, Some(RestoreOutcome::Restored));
            assert_eq!(clipboard(&clip, plain), "orig");

            // #749: transcript paste copy passes --sensitive, while restoring
            // the user's pre-existing clipboard does not.
            let copies = std::fs::read_to_string(clip.join("copies")).unwrap();
            let copy_lines: Vec<&str> = copies.lines().collect();
            assert_eq!(
                copy_lines,
                vec![
                    "--type text/plain;charset=utf-8 --sensitive",
                    "--type text/plain;charset=utf-8",
                ]
            );

            // A copy made after the paste wins over the restore.
            set_clipboard(&clip, &[(plain, "orig")]);
            output(300).output("dictated").await.unwrap();
            set_clipboard(&clip, &[(plain, "newer copy")]);
            assert_eq!(wait_pending().await, Some(RestoreOutcome::KeptNewerCopy));
            assert_eq!(clipboard(&clip, plain), "newer copy");

            // A failed read is not an empty clipboard: the paste goes ahead,
            // and nothing is restored over it.
            set_clipboard(&clip, &[(plain, "orig")]);
            std::fs::write(clip.join("fail"), "").unwrap();
            output(50).output("dictated").await.unwrap();
            std::fs::remove_file(clip.join("fail")).unwrap();
            assert_eq!(wait_pending().await, None);
            assert_eq!(clipboard(&clip, plain), "dictated");

            // A clipboard owner that never answers costs the read deadline,
            // not the dictation, and the reader's own children are reaped.
            set_clipboard(&clip, &[(plain, "orig")]);
            std::fs::write(clip.join("stall"), "").unwrap();
            let started = Instant::now();
            output(50).output("dictated").await.unwrap();
            std::fs::remove_file(clip.join("stall")).unwrap();
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "{:?}",
                started.elapsed()
            );
            assert_eq!(clipboard(&clip, plain), "dictated");
            let child: i32 = std::fs::read_to_string(clip.join("stall-child"))
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            tokio::time::sleep(Duration::from_millis(200)).await;
            let alive = std::fs::read_to_string(format!("/proc/{child}/stat"))
                .map(|stat| !stat.contains(") Z "))
                .unwrap_or(false);
            assert!(!alive, "wl-paste's child {child} outlived the deadline");
            assert_eq!(wait_pending().await, None);

            // A second paste inside the first one's delay restores the
            // user's original, not the first transcript.
            set_clipboard(&clip, &[(plain, "orig")]);
            output(2_000).output("first").await.unwrap();
            output(50).output("second").await.unwrap();
            assert_eq!(wait_pending().await, Some(RestoreOutcome::Restored));
            assert_eq!(clipboard(&clip, plain), "orig");
        }
    }

    mod hyprland_window_guard {
        use super::*;
        use crate::output::{output_with_fallback_report, Delivery, OutputOptions};
        use std::path::{Path, PathBuf};
        use std::sync::{Arc, Mutex};

        fn fake_hyprctl(dir: &Path, body: &str) -> (PathBuf, PathBuf) {
            let log = dir.join("hyprctl.log");
            let script = dir.join("hyprctl");
            crate::test_support::write_script(
                &script,
                &format!(
                    "#!/bin/sh\nIFS='|'; echo \"$*\" >> '{}'\n{}\n",
                    log.display(),
                    body
                ),
            );
            (script, log)
        }

        fn calls(log: &Path) -> Vec<String> {
            std::fs::read_to_string(log)
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect()
        }

        fn no_hooks() -> OutputOptions<'static> {
            OutputOptions {
                history_context: None,
                pre_output_command: None,
                post_output_command: None,
                wait_for_modifier_release: false,
                modifier_release_timeout: std::time::Duration::ZERO,
            }
        }

        struct PanickingFallback;

        #[async_trait::async_trait]
        impl TextOutput for PanickingFallback {
            async fn output(&self, _text: &str) -> Result<(), OutputError> {
                panic!("fallback driver must not run when Hyprland paste guard blocks paste");
            }
            async fn is_available(&self) -> bool {
                true
            }
            fn name(&self) -> &'static str {
                "wtype"
            }
        }

        #[tokio::test]
        async fn guarded_paste_succeeds_when_original_window_is_unchanged() {
            let dir = tempfile::tempdir().unwrap();
            let (prog, log) = fake_hyprctl(
                dir.path(),
                r#"case "$1" in
                    activewindow) echo '{"address":"0x55ddf20557b0","mapped":true,"hidden":false}' ;;
                    dispatch) echo ok ;;
                esac"#,
            );
            let copied = Arc::new(Mutex::new(Vec::new()));
            let paste = PasteOutput::new(
                true,
                None,
                Some("ctrl+v".into()),
                None,
                Some(vec![OutputDriver::Hyprland, OutputDriver::Wtype]),
                0,
                0,
                false,
                200,
            )
            .with_hyprland_original_window(true, Some("0x55ddf20557b0".into()))
            .with_hyprland(HyprlandDispatch::with_program_and_session(&prog, true))
            .with_modifiers_released(true)
            .with_clipboard_sink(copied.clone());

            let chain: Vec<Box<dyn TextOutput>> =
                vec![Box::new(paste), Box::new(PanickingFallback)];
            let (report, res) =
                output_with_fallback_report(&chain, "hello world", no_hooks()).await;
            let delivered = res.unwrap();
            assert_eq!(delivered.delivery, Delivery::Delivered);
            assert_eq!(report.delivered_by, Some("paste (clipboard + keystroke)"));
            assert_eq!(*copied.lock().unwrap(), vec!["hello world"]);
            // Stage 1 verify, Stage 2 recheck + paste dispatch, auto_submit recheck + Return.
            assert_eq!(
                calls(&log),
                vec![
                    "activewindow|-j",
                    "activewindow|-j",
                    r#"dispatch|hl.dsp.send_shortcut({ mods = "CTRL", key = "v" })"#,
                    "activewindow|-j",
                    r#"dispatch|hl.dsp.send_shortcut({ mods = "", key = "Return" })"#,
                ]
            );
        }

        #[tokio::test]
        async fn guarded_paste_copies_without_pasting_when_active_window_changed() {
            let dir = tempfile::tempdir().unwrap();
            let (prog, log) = fake_hyprctl(
                dir.path(),
                r#"case "$1" in
                    activewindow) echo '{"address":"0x999999999999","mapped":true,"hidden":false}' ;;
                    dispatch) echo ok ;;
                esac"#,
            );
            let copied = Arc::new(Mutex::new(Vec::new()));
            let paste = PasteOutput::new(
                false,
                None,
                Some("ctrl+v".into()),
                None,
                Some(vec![OutputDriver::Hyprland, OutputDriver::Wtype]),
                0,
                0,
                false,
                200,
            )
            .with_hyprland_original_window(true, Some("0x55ddf20557b0".into()))
            .with_hyprland(HyprlandDispatch::with_program_and_session(&prog, true))
            .with_modifiers_released(true)
            .with_clipboard_sink(copied.clone());

            let chain: Vec<Box<dyn TextOutput>> =
                vec![Box::new(paste), Box::new(PanickingFallback)];
            let (report, res) =
                output_with_fallback_report(&chain, "switched apps", no_hooks()).await;
            let delivered = res.unwrap();
            assert_eq!(delivered.delivery, Delivery::CopiedWindowChanged);
            assert_eq!(delivered.driver, "clipboard");
            assert!(delivered.fell_back);
            assert_eq!(report.delivered_by, Some("clipboard"));
            assert_eq!(*copied.lock().unwrap(), vec!["switched apps"]);
            // No dispatch or focus command was ever sent.
            assert_eq!(calls(&log), vec!["activewindow|-j"]);
        }

        #[tokio::test]
        async fn guarded_paste_rechecks_window_right_before_sending_shortcut() {
            let dir = tempfile::tempdir().unwrap();
            let marker = dir.path().join("first-seen");
            let (prog, log) = fake_hyprctl(
                dir.path(),
                &format!(
                    r#"case "$1" in
                        activewindow)
                            if [ ! -f '{m}' ]; then
                                : > '{m}'
                                echo '{{"address":"0x55ddf20557b0","mapped":true,"hidden":false}}'
                            else
                                echo '{{"address":"0xdeadbeef","mapped":true,"hidden":false}}'
                            fi
                            ;;
                        dispatch) echo ok ;;
                    esac"#,
                    m = marker.display()
                ),
            );
            let copied = Arc::new(Mutex::new(Vec::new()));
            let paste = PasteOutput::new(
                false,
                None,
                Some("ctrl+v".into()),
                None,
                Some(vec![OutputDriver::Hyprland, OutputDriver::Wtype]),
                0,
                0,
                false,
                200,
            )
            .with_hyprland_original_window(true, Some("0x55ddf20557b0".into()))
            .with_hyprland(HyprlandDispatch::with_program_and_session(&prog, true))
            .with_modifiers_released(true)
            .with_clipboard_sink(copied.clone());

            let chain: Vec<Box<dyn TextOutput>> =
                vec![Box::new(paste), Box::new(PanickingFallback)];
            let (_, res) =
                output_with_fallback_report(&chain, "mid-flight switch", no_hooks()).await;
            let delivered = res.unwrap();
            assert_eq!(delivered.delivery, Delivery::CopiedWindowChanged);
            assert_eq!(*copied.lock().unwrap(), vec!["mid-flight switch"]);
            // Checked before copy and rechecked right before dispatch; never dispatched.
            assert_eq!(calls(&log), vec!["activewindow|-j", "activewindow|-j"]);
        }

        #[tokio::test]
        async fn guarded_paste_copies_when_target_unverifiable_or_guard_unavailable() {
            let dir = tempfile::tempdir().unwrap();
            let (prog, log) = fake_hyprctl(dir.path(), "echo ok");

            // Case A: no original window captured at recording start.
            let copied_a = Arc::new(Mutex::new(Vec::new()));
            let paste_missing_origin = PasteOutput::new(
                false,
                None,
                Some("ctrl+v".into()),
                None,
                None,
                0,
                0,
                false,
                200,
            )
            .with_hyprland_original_window(true, None)
            .with_hyprland(HyprlandDispatch::with_program_and_session(&prog, true))
            .with_modifiers_released(true)
            .with_clipboard_sink(copied_a.clone());

            let chain_a: Vec<Box<dyn TextOutput>> =
                vec![Box::new(paste_missing_origin), Box::new(PanickingFallback)];
            let delivered = output_with_fallback_report(&chain_a, "no origin", no_hooks())
                .await
                .1
                .unwrap();
            assert_eq!(delivered.delivery, Delivery::CopiedWindowChanged);
            assert_eq!(*copied_a.lock().unwrap(), vec!["no origin"]);

            // Case B: Hyprland guard unavailable (outside Hyprland session).
            let copied_b = Arc::new(Mutex::new(Vec::new()));
            let paste_no_hypr = PasteOutput::new(
                false,
                None,
                Some("ctrl+v".into()),
                None,
                None,
                0,
                0,
                false,
                200,
            )
            .with_hyprland_original_window(true, Some("0x55ddf20557b0".into()))
            .with_hyprland(HyprlandDispatch::with_program_and_session(&prog, false))
            .with_modifiers_released(true)
            .with_clipboard_sink(copied_b.clone());

            let chain_b: Vec<Box<dyn TextOutput>> =
                vec![Box::new(paste_no_hypr), Box::new(PanickingFallback)];
            let delivered = output_with_fallback_report(&chain_b, "no hyprland", no_hooks())
                .await
                .1
                .unwrap();
            assert_eq!(delivered.delivery, Delivery::CopiedWindowChanged);
            assert_eq!(*copied_b.lock().unwrap(), vec!["no hyprland"]);
            assert!(calls(&log).is_empty());
        }

        #[tokio::test]
        async fn guarded_paste_copies_when_physical_modifier_is_held() {
            let dir = tempfile::tempdir().unwrap();
            let (prog, log) = fake_hyprctl(
                dir.path(),
                r#"case "$1" in
                    activewindow) echo '{"address":"0x55ddf20557b0","mapped":true,"hidden":false}' ;;
                    dispatch) echo ok ;;
                esac"#,
            );
            let copied = Arc::new(Mutex::new(Vec::new()));
            let paste = PasteOutput::new(
                false,
                None,
                Some("ctrl+v".into()),
                None,
                Some(vec![OutputDriver::Hyprland]),
                0,
                0,
                false,
                200,
            )
            .with_hyprland_original_window(true, Some("0x55ddf20557b0".into()))
            .with_hyprland(HyprlandDispatch::with_program_and_session(&prog, true))
            .with_modifiers_released(false)
            .with_clipboard_sink(copied.clone());

            let chain: Vec<Box<dyn TextOutput>> =
                vec![Box::new(paste), Box::new(PanickingFallback)];
            let delivered = output_with_fallback_report(&chain, "mod held", no_hooks())
                .await
                .1
                .unwrap();
            assert_eq!(delivered.delivery, Delivery::CopiedWindowChanged);
            assert_eq!(*copied.lock().unwrap(), vec!["mod held"]);
            assert_eq!(calls(&log), vec!["activewindow|-j"]);
        }

        #[tokio::test]
        async fn default_off_leaves_hyprland_paste_behavior_unchanged() {
            let dir = tempfile::tempdir().unwrap();
            let (prog, log) = fake_hyprctl(dir.path(), "echo ok");
            let copied = Arc::new(Mutex::new(Vec::new()));
            let paste = PasteOutput::new(
                false,
                None,
                Some("ctrl+v".into()),
                None,
                Some(vec![OutputDriver::Hyprland]),
                0,
                0,
                false,
                200,
            )
            .with_hyprland_original_window(false, None)
            .with_hyprland(HyprlandDispatch::with_program_and_session(&prog, true))
            .with_modifiers_released(false)
            .with_clipboard_sink(copied.clone());

            paste.output("default off").await.unwrap();
            assert_eq!(*copied.lock().unwrap(), vec!["default off"]);
            // Never queried activewindow; dispatched directly via Hyprland.
            assert_eq!(
                calls(&log),
                vec![r#"dispatch|hl.dsp.send_shortcut({ mods = "CTRL", key = "v" })"#]
            );
        }
    }
}
