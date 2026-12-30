//! Output configuration (drivers, modes, layout hints).

use serde::{Deserialize, Serialize};

use std::collections::HashMap;
use std::path::PathBuf;

use super::default_true;
use super::xkb_hint::default_language_to_layout;
use super::{NotificationConfig, PostProcessConfig};

fn default_restore_clipboard_delay() -> u32 {
    200 // 200ms - delay for paste to complete before restoring clipboard
}

fn default_focus_restore_delay_ms() -> u32 {
    50 // 50ms - settle time after re-focusing the start window
}

fn default_wl_ime_type_timeout_ms() -> u64 {
    2000 // 2s - bound wait for text-input-v3 activation before falling back
}

/// Text output configuration
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct OutputConfig {
    /// Primary output mode
    #[serde(default)]
    pub mode: OutputMode,

    /// Fall back to clipboard if typing fails
    #[serde(default = "default_true")]
    pub fallback_to_clipboard: bool,

    /// Keep the text of a transcription no output method could deliver, as
    /// a file under the state directory's `undelivered/`, readable only by
    /// the user, and name that file in the failure notification. Off means
    /// no file is saved, the notification does not quote the text, and an
    /// undelivered dictation is gone.
    #[serde(default = "default_true")]
    pub keep_undelivered_text: bool,

    /// When a streaming engine's text reaches the output. `live` (default)
    /// types each segment as it is transcribed and skips post-processing.
    /// `on_stop` transcribes live while recording but types nothing until
    /// the recording stops, then processes the whole transcript once, like a
    /// batch dictation (text processing with the recording's profile
    /// vocabulary, the post-process command, the output mode).
    #[serde(default)]
    pub streaming_commit: StreamingCommit,

    /// File that mirrors what a streaming session has heard so far
    /// (finalized text plus the open partial), rewritten atomically as words
    /// arrive and emptied when the dictation is over. For an OSD or status
    /// bar that shows live words while nothing is typed
    /// (`streaming_commit = "on_stop"`). "auto" is
    /// `$XDG_RUNTIME_DIR/voxtype/live_text`. Default: unset (off).
    #[serde(default)]
    pub streaming_preview_file: Option<String>,
    /// With `streaming_commit = "on_stop"`: when the recording stops,
    /// transcribe the whole recording again with the active engine's batch
    /// path and deliver that instead of the streamed transcript. The batch
    /// pass sees the audio on both sides of every word, where the stream
    /// decided each word from a few seconds before it. The streamed
    /// transcript is kept if the pass fails or returns nothing.
    #[serde(default)]
    pub streaming_final_pass: bool,

    /// Custom driver order for type mode (overrides default: wtype -> dotool -> ydotool -> clipboard)
    /// Specify which drivers to try and in what order.
    /// Example: ["ydotool", "wtype"] to prefer ydotool over wtype
    ///
    /// Paste mode (`mode = "paste"`) also honours this for its keystroke
    /// step, filtered to the drivers that can simulate a keystroke (wtype,
    /// eitype, ydotool, hyprland); dotool/clipboard/xclip entries are ignored
    /// there. If the order contains none of wtype, eitype and ydotool, paste
    /// mode appends wtype -> eitype -> ydotool after any `hyprland` entry.
    /// `hyprland` is paste-only and skipped in type mode (#938). See #750: wtype's keymap remapping makes
    /// keycode-based XWayland clients (xfreerdp and similar) receive Escape
    /// instead of the paste keystroke, so putting ydotool first here is the
    /// workaround for that class of client.
    #[serde(default)]
    pub driver_order: Option<Vec<OutputDriver>>,

    /// Notification settings
    #[serde(default)]
    pub notification: NotificationConfig,

    /// Delay between typed characters (ms), 0 for fastest
    #[serde(default)]
    pub type_delay_ms: u32,

    /// Delay before typing starts (ms), allows virtual keyboard to initialize
    /// Helps prevent first character from being dropped on some compositors
    #[serde(default)]
    pub pre_type_delay_ms: u32,

    /// Whether `pre_type_delay_ms` was set explicitly (in config, env, or CLI)
    /// so paste mode can distinguish an explicit `0` from an omitted default.
    #[serde(skip)]
    pub pre_type_delay_ms_explicit: bool,

    /// DEPRECATED: Use pre_type_delay_ms instead. Kept for backwards compatibility.
    #[serde(default)]
    pub wtype_delay_ms: u32,

    /// Automatically submit (send Enter key) after outputting transcribed text
    /// Useful for chat applications, command lines, or forms where you want
    /// to auto-submit after dictation
    #[serde(default)]
    pub auto_submit: bool,

    /// Per-application auto-submit overrides: window pattern -> whether
    /// auto_submit applies in that app. Patterns are case-insensitive
    /// substrings matched against the focused window's class (e.g. "Slack",
    /// "kitty") or title; the longest matching pattern wins. When no pattern
    /// matches, the global `auto_submit` setting applies.
    #[serde(default)]
    pub auto_submit_apps: HashMap<String, bool>,

    /// Text to append after each transcription (e.g., " " for a space)
    /// Appended after the transcription but before auto_submit
    /// Useful for separating sentences when dictating paragraphs incrementally
    #[serde(default)]
    pub append_text: Option<String>,

    /// Convert newlines to Shift+Enter instead of regular Enter
    /// Useful for applications where Enter submits (e.g., Cursor IDE, Slack, Discord)
    #[serde(default)]
    pub shift_enter_newlines: bool,

    /// Prefix wtype output with a Shift key press/release
    /// Workaround for apps (e.g., Discord) that drop the first CJK character
    #[serde(default)]
    pub wtype_shift_prefix: bool,

    /// Command to run when recording starts (e.g., switch to compositor submap)
    /// Useful for entering a mode where cancel keybindings are effective
    #[serde(default)]
    pub pre_recording_command: Option<String>,

    /// Command to run before typing output (e.g., compositor submap switch)
    /// Useful for blocking modifier keys at the compositor level
    #[serde(default)]
    pub pre_output_command: Option<String>,

    /// Command to run after typing output (e.g., reset compositor submap)
    /// Runs even if typing fails, to ensure cleanup
    #[serde(default)]
    pub post_output_command: Option<String>,

    /// Global switch for post-processing (default: true).
    /// Set to `false` to disable `[output.post_process]`, profile
    /// `post_process_command`, and meeting post-processing without removing
    /// their config entries. Can still be overridden for one recording via
    /// `voxtype record start --post-process`.
    #[serde(default = "default_true")]
    pub post_process_enabled: bool,

    /// Optional post-processing command configuration
    /// Pipes transcribed text through an external command before output
    #[serde(default)]
    pub post_process: Option<PostProcessConfig>,

    /// Keystroke to simulate for paste mode (e.g., "ctrl+v", "shift+insert", "ctrl+shift+v"),
    /// or "auto" to send ctrl+v to GUI apps and `paste_keys_terminal` to terminals.
    /// Defaults to "auto" if not specified
    #[serde(default)]
    pub paste_keys: Option<String>,

    /// Keystroke paste mode sends when the focused window is a terminal
    /// (detected on Hyprland, Sway and niri). Defaults to "ctrl+shift+v".
    /// Setting it alongside an explicit `paste_keys` makes that keystroke
    /// terminal-aware too.
    #[serde(default)]
    pub paste_keys_terminal: Option<String>,

    /// Keyboard layout for dotool (e.g., "de" for German, "fr" for French)
    /// Required for non-US keyboard layouts when using dotool
    #[serde(default)]
    pub dotool_xkb_layout: Option<String>,

    /// Keyboard layout variant for dotool (e.g., "nodeadkeys")
    #[serde(default)]
    pub dotool_xkb_variant: Option<String>,

    /// Layout assigned to the dedicated Voxtype uinput keyboard (required).
    #[serde(default)]
    pub uinput_xkb_layout: Option<String>,

    /// Variant assigned to the dedicated Voxtype uinput keyboard.
    #[serde(default)]
    pub uinput_xkb_variant: Option<String>,

    /// Optional device readiness hook; receives the compiled XKB map on stdin.
    #[serde(default)]
    pub uinput_ready_command: Option<String>,

    /// Keyboard layout for eitype (e.g., "de" for German, "ru" for Russian).
    /// Passed to eitype as `-l <layout>`. Overrides the system XKB layout
    /// while eitype is typing, then restores it when eitype exits.
    /// Required when the transcribed language does not match the active
    /// system layout (see issue #180).
    #[serde(default)]
    pub eitype_xkb_layout: Option<String>,

    /// Keyboard layout variant for eitype (e.g., "dvorak", "colemak").
    /// Passed to eitype as `--variant <variant>`.
    #[serde(default)]
    pub eitype_xkb_variant: Option<String>,

    /// Mapping from detected language code (two-letter ISO 639-1) to XKB
    /// keyboard layout. When voxtype's transcriber reports a language for the
    /// current transcription and no explicit `eitype_xkb_layout` /
    /// `dotool_xkb_layout` is set, the layout is looked up here.
    ///
    /// Built-in defaults cover the common cases (en→us, ru→ru, de→de, ...);
    /// see [`default_language_to_layout`]. Users can override or extend the
    /// map in config to handle layouts that differ from the language code
    /// (e.g. `pt = "br"` for Brazilian Portuguese).
    ///
    /// Set to an empty map (or remove all entries) to disable automatic
    /// layout selection from the detected language.
    #[serde(default = "default_language_to_layout")]
    pub language_to_layout: std::collections::HashMap<String, String>,

    /// Mapping from detected language code (two-letter ISO 639-1) to XKB
    /// keyboard layout variant. Applied per transcription, after
    /// `language_to_layout`, when no explicit `eitype_xkb_variant` /
    /// `dotool_xkb_variant` is set.
    ///
    /// This is intentionally empty by default. Variants are user-specific
    /// layout choices (for example, Russian phonetic vs standard).
    #[serde(default)]
    pub language_to_variant: std::collections::HashMap<String, String>,

    /// File path for file output mode (required when mode = "file")
    /// Also used as default path for --output-file CLI flag
    #[serde(default)]
    pub file_path: Option<PathBuf>,

    /// File write mode: "overwrite" (default) or "append"
    /// Applies to both config-based file output and --output-file CLI flag
    #[serde(default)]
    pub file_mode: FileMode,

    /// Restore original clipboard content after paste mode completes
    /// Saves clipboard before transcription, restores it after paste keystroke
    #[serde(default)]
    pub restore_clipboard: bool,

    /// Delay after paste before restoring clipboard content (milliseconds)
    /// Allows time for the paste operation to complete
    #[serde(default = "default_restore_clipboard_delay")]
    pub restore_clipboard_delay_ms: u32,

    /// Return keyboard focus to the window that was focused when recording
    /// started, right before text output is delivered.
    ///
    /// Useful when you start dictating in one window and then look at other
    /// windows or desktops while speaking: when the transcription is ready,
    /// the window you started in is focused again and the text lands there
    /// instead of wherever focus happens to be at that moment.
    ///
    /// The focused window is detected automatically per session:
    /// - Hyprland (via `hyprctl`), sway and i3 (via `swaymsg`/`i3-msg`),
    ///   X11 (via `xdotool`), and macOS (via System Events) are supported.
    /// - Other Wayland compositors (GNOME, KDE) have no supported query
    ///   mechanism; the feature stays inactive there and output follows
    ///   focus exactly as before (fail-safe by design).
    #[serde(default)]
    pub return_to_start_window: bool,

    /// Delay in milliseconds after re-focusing the start window before text
    /// output begins. Gives the window manager and target application time
    /// to process the focus change so the text is not delivered to the
    /// previously focused window. Only applied when a start window was
    /// actually re-focused.
    #[serde(default = "default_focus_restore_delay_ms")]
    pub focus_restore_delay_ms: u32,

    /// Opt-in original-window guard for Hyprland paste (#1153). When enabled,
    /// recording start snapshots the active Hyprland window address; at paste
    /// delivery, Hyprland's native shortcut path only runs if that same
    /// eligible window is still active (rechecked right before dispatching)
    /// and physical modifiers are released. Otherwise the transcript stays on
    /// the clipboard with a copied outcome, focus is left untouched, and
    /// alternate keystroke injection is skipped.
    #[serde(default)]
    pub hyprland_require_original_window: bool,

    /// Wait for modifier keys (Ctrl/Alt/Shift/Super) to be released before
    /// typing transcribed text. Prevents the typed letters from combining
    /// with held modifiers and triggering compositor or application
    /// keybindings (e.g. Super+X, Ctrl+W).
    ///
    /// Needs to read `/dev/input` (the `input` group); without it the guard
    /// is skipped and output proceeds as before. Compositor submaps
    /// (`voxtype setup compositor`) avoid the problem without that access.
    #[serde(default = "default_true")]
    pub wait_for_modifier_release: bool,

    /// Maximum time (milliseconds) to wait for modifier keys to be released
    /// before falling back to clipboard output. Prevents a stuck modifier from
    /// indefinitely blocking transcription delivery.
    #[serde(default = "default_modifier_release_timeout_ms")]
    pub modifier_release_timeout_ms: u64,

    /// Maximum time (milliseconds) to wait for `wl-ime-type` to commit each
    /// chunk before treating focus as missing (`NoTextField`) and advancing
    /// the fallback chain. Without a focused `text-input-v3` field (such as
    /// on XWayland windows), `wl-ime-type` otherwise waits indefinitely for
    /// compositor activation.
    #[serde(default = "default_wl_ime_type_timeout_ms")]
    pub wl_ime_type_timeout_ms: u64,
}

impl Default for OutputConfig {
    fn default() -> Self {
        Self {
            mode: OutputMode::default(),
            fallback_to_clipboard: true,
            keep_undelivered_text: true,
            streaming_commit: StreamingCommit::Live,
            streaming_preview_file: None,
            streaming_final_pass: false,
            driver_order: None,
            notification: NotificationConfig::default(),
            type_delay_ms: 0,
            pre_type_delay_ms: 0,
            pre_type_delay_ms_explicit: false,
            wtype_delay_ms: 0,
            auto_submit: false,
            auto_submit_apps: HashMap::new(),
            append_text: None,
            shift_enter_newlines: false,
            wtype_shift_prefix: false,
            pre_recording_command: None,
            pre_output_command: None,
            post_output_command: None,
            post_process_enabled: true,
            post_process: None,
            paste_keys: None,
            paste_keys_terminal: None,
            dotool_xkb_layout: None,
            dotool_xkb_variant: None,
            uinput_xkb_layout: None,
            uinput_xkb_variant: None,
            uinput_ready_command: None,
            eitype_xkb_layout: None,
            eitype_xkb_variant: None,
            language_to_layout: default_language_to_layout(),
            language_to_variant: HashMap::new(),
            file_path: None,
            file_mode: FileMode::default(),
            restore_clipboard: false,
            restore_clipboard_delay_ms: default_restore_clipboard_delay(),
            return_to_start_window: false,
            focus_restore_delay_ms: default_focus_restore_delay_ms(),
            hyprland_require_original_window: false,
            wait_for_modifier_release: true,
            modifier_release_timeout_ms: default_modifier_release_timeout_ms(),
            wl_ime_type_timeout_ms: default_wl_ime_type_timeout_ms(),
        }
    }
}

fn default_modifier_release_timeout_ms() -> u64 {
    750
}

impl OutputConfig {
    /// Resolve the per-app auto-submit override for a focused window.
    ///
    /// Patterns are case-insensitive substrings matched against the window
    /// class or title; the longest matching pattern wins so specific rules
    /// beat broad ones (e.g. "neovim" beats "kitty"). On equal length a
    /// class match beats a title-only match, then lexical order decides, so
    /// the result never depends on HashMap iteration order. Returns `None`
    /// when no pattern matches, in which case the global `auto_submit`
    /// applies.
    pub fn resolve_auto_submit_apps(&self, class: &str, title: &str) -> Option<bool> {
        let lower_class = class.to_lowercase();
        let lower_title = title.to_lowercase();
        self.auto_submit_apps
            .iter()
            .filter_map(|(pattern, submit)| {
                let lower = pattern.to_lowercase();
                let class_hit = lower_class.contains(&lower);
                let title_hit = lower_title.contains(&lower);
                (class_hit || title_hit).then_some((pattern, class_hit, *submit))
            })
            .max_by(|(a, a_class, _), (b, b_class, _)| {
                a.len()
                    .cmp(&b.len())
                    .then(a_class.cmp(b_class))
                    .then(b.cmp(a))
            })
            .map(|(_, _, submit)| submit)
    }

    /// The post-process table, when post-processing is enabled and it names a
    /// command to run or a model backend. A table with an empty command and the
    /// default backend is only holding options, and post-processing is off.
    pub fn active_post_process(&self) -> Option<&PostProcessConfig> {
        if !self.post_process_enabled {
            return None;
        }
        self.configured_post_process()
    }

    /// The configured post-process table whenever it names a command or model
    /// backend, ignoring `post_process_enabled`. Used when a single recording
    /// explicitly enables post-processing via `--post-process`.
    pub fn configured_post_process(&self) -> Option<&PostProcessConfig> {
        self.post_process.as_ref().filter(|p| p.is_active())
    }

    /// Get the effective pre-type delay, handling deprecated wtype_delay_ms
    pub fn effective_pre_type_delay_ms(&self) -> u32 {
        if self.wtype_delay_ms > 0 {
            if self.pre_type_delay_ms > 0 {
                // Both set - prefer new option, warn about deprecated
                tracing::warn!(
                    "Both pre_type_delay_ms and wtype_delay_ms are set. \
                     Using pre_type_delay_ms={}. wtype_delay_ms is deprecated.",
                    self.pre_type_delay_ms
                );
                self.pre_type_delay_ms
            } else {
                // Only deprecated option set - use it with warning
                tracing::warn!("wtype_delay_ms is deprecated, use pre_type_delay_ms instead");
                self.wtype_delay_ms
            }
        } else {
            self.pre_type_delay_ms
        }
    }

    /// Get the effective pre-paste delay for paste mode.
    ///
    /// Paste mode defaults to 20ms when no delay is configured (headroom for
    /// clipboard sync on XWayland/Electron), while honoring an explicit
    /// `pre_type_delay_ms = 0` verbatim.
    pub fn effective_paste_delay_ms(&self) -> u32 {
        let delay = self.effective_pre_type_delay_ms();
        if delay > 0 || self.pre_type_delay_ms_explicit {
            delay
        } else {
            20
        }
    }
}

/// Output mode selection
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum OutputMode {
    /// Simulate keyboard input (requires ydotool)
    #[default]
    Type,
    /// Copy to clipboard (wl-copy on Wayland, xclip on X11)
    Clipboard,
    /// Copy to clipboard then paste with Ctrl+V (requires wl-copy and ydotool)
    Paste,
    /// Write transcription to a file
    File,
}

/// Output driver for typing text
/// Used to specify preferred drivers in the fallback chain
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum OutputDriver {
    /// Native Linux virtual keyboard; exclusive and never uses the clipboard.
    Uinput,
    /// wtype - Wayland-native via virtual-keyboard protocol, best Unicode/CJK support
    Wtype,
    /// eitype - Wayland via libei/EI protocol, works on GNOME/KDE
    Eitype,
    /// portal - persistent XDG RemoteDesktop session (NotifyKeyboardKeysym)
    #[cfg(feature = "portal")]
    Portal,
    /// dotool - Works on X11/Wayland/TTY, supports keyboard layouts
    Dotool,
    /// xdotool - X11 via XTEST, no daemon required
    Xdotool,
    /// kwtype - KDE Plasma Wayland via KWin's Fake Input protocol
    Kwtype,
    /// kwin-type - KDE Plasma Wayland via KWin's Fake Input + Keystate protocols (KWin >= 6.8)
    #[serde(rename = "kwin-type")]
    KwinType,
    /// ydotool - Works on X11/Wayland/TTY, requires daemon
    Ydotool,
    /// Clipboard via wl-copy (Wayland)
    Clipboard,
    /// Clipboard via xclip (X11)
    Xclip,
    /// Hyprland's own `send_shortcut` dispatcher via hyprctl. Paste mode
    /// only: it sends the paste keystroke and the auto-submit Enter, never
    /// text. Opt-in; never part of a default order.
    Hyprland,
    /// fcitx5 input method via the fcitx5-dictation add-on (D-Bus); commits text
    /// without key presses. Opt-in: not in the default order.
    Fcitx5,
    /// wl-ime-type - Wayland input-method-v2 text commitment without an IME
    /// or clipboard. Opt-in: not in the default order.
    #[serde(rename = "wl-ime-type")]
    WlImeType,
}

impl OutputDriver {
    /// Whether the driver can type text in `mode = "type"`.
    pub fn types_text(self) -> bool {
        !matches!(self, OutputDriver::Hyprland)
    }
}

impl std::fmt::Display for OutputDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OutputDriver::Uinput => write!(f, "uinput"),
            OutputDriver::Wtype => write!(f, "wtype"),
            OutputDriver::Eitype => write!(f, "eitype"),
            #[cfg(feature = "portal")]
            OutputDriver::Portal => write!(f, "portal"),
            OutputDriver::Dotool => write!(f, "dotool"),
            OutputDriver::Xdotool => write!(f, "xdotool"),
            OutputDriver::Kwtype => write!(f, "kwtype"),
            OutputDriver::KwinType => write!(f, "kwin-type"),
            OutputDriver::Ydotool => write!(f, "ydotool"),
            OutputDriver::Clipboard => write!(f, "clipboard"),
            OutputDriver::Xclip => write!(f, "xclip"),
            OutputDriver::Hyprland => write!(f, "hyprland"),
            OutputDriver::Fcitx5 => write!(f, "fcitx5"),
            OutputDriver::WlImeType => write!(f, "wl-ime-type"),
        }
    }
}

impl std::str::FromStr for OutputDriver {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "uinput" => Ok(OutputDriver::Uinput),
            "wtype" => Ok(OutputDriver::Wtype),
            "eitype" => Ok(OutputDriver::Eitype),
            #[cfg(feature = "portal")]
            "portal" => Ok(OutputDriver::Portal),
            "dotool" => Ok(OutputDriver::Dotool),
            "xdotool" => Ok(OutputDriver::Xdotool),
            "kwtype" => Ok(OutputDriver::Kwtype),
            "kwin-type" | "kwintype" => Ok(OutputDriver::KwinType),
            "ydotool" => Ok(OutputDriver::Ydotool),
            "clipboard" => Ok(OutputDriver::Clipboard),
            "xclip" => Ok(OutputDriver::Xclip),
            "hyprland" => Ok(OutputDriver::Hyprland),
            "fcitx5" => Ok(OutputDriver::Fcitx5),
            "wl-ime-type" | "wlimetype" => Ok(OutputDriver::WlImeType),
            _ => Err(format!(
                "Unknown driver '{}'. Valid options: uinput, wtype, eitype, portal, dotool, xdotool, kwtype, kwin-type, ydotool, clipboard, xclip, hyprland, fcitx5, wl-ime-type",
                s
            )),
        }
    }
}

impl OutputConfig {
    /// `streaming_preview_file` as a path: `None` when unset or turned off
    /// (the same spellings as `state_file`), "auto" for the runtime
    /// directory's `live_text`.
    pub fn resolve_streaming_preview_file(&self) -> Option<PathBuf> {
        let path = self.streaming_preview_file.as_deref()?.trim();
        match path.to_ascii_lowercase().as_str() {
            "" | "disabled" | "none" | "off" | "false" => None,
            "auto" => Some(crate::config::Config::runtime_dir().join("live_text")),
            _ => Some(PathBuf::from(path)),
        }
    }
}

/// When a streaming engine's text reaches the output (`[output]
/// streaming_commit`).
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum StreamingCommit {
    /// Type each segment at the cursor as soon as it is transcribed.
    #[default]
    Live,
    /// Type nothing while recording; when the recording stops, deliver the
    /// whole transcript once through the batch result path.
    OnStop,
}

/// The values `[output] streaming_commit` accepts, in the order the schema
/// and `--streaming-commit` offer them.
pub const STREAMING_COMMIT_CHOICES: &[&str] = &["live", "on_stop"];

impl StreamingCommit {
    /// Parse a config, CLI or environment value.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "live" => Some(Self::Live),
            "on_stop" => Some(Self::OnStop),
            _ => None,
        }
    }
}

/// File write mode when using file output
#[derive(
    Debug,
    Clone,
    Deserialize,
    Serialize,
    PartialEq,
    Eq,
    Default,
    strum::EnumString,
    strum::VariantNames,
)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase", ascii_case_insensitive)]
pub enum FileMode {
    /// Overwrite the file on each transcription (default)
    #[default]
    Overwrite,
    /// Append to the file on each transcription
    Append,
}

impl OutputConfig {
    /// Apply `VOXTYPE_*` environment overrides to this section.
    pub(crate) fn apply_env(&mut self, env: &crate::config::load::Env) {
        if let Some(value) = env.var("VOXTYPE_STREAMING_COMMIT") {
            match StreamingCommit::parse(&value) {
                Some(commit) => self.streaming_commit = commit,
                None => tracing::warn!(
                    "Ignoring VOXTYPE_STREAMING_COMMIT={value:?}: expected \"live\" or \"on_stop\""
                ),
            }
        }
        if let Some(path) = env.var("VOXTYPE_STREAMING_PREVIEW_FILE") {
            self.streaming_preview_file = Some(path);
        }
        if let Some(value) = env.var("VOXTYPE_STREAMING_FINAL_PASS") {
            self.streaming_final_pass = crate::config::load::parse_bool_env(&value);
        }
        if let Some(layout) = env.var("VOXTYPE_UINPUT_XKB_LAYOUT") {
            self.uinput_xkb_layout = Some(layout);
        }
        if let Some(variant) = env.var("VOXTYPE_UINPUT_XKB_VARIANT") {
            self.uinput_xkb_variant = Some(variant);
        }
        if let Some(command) = env.var("VOXTYPE_UINPUT_READY_COMMAND") {
            self.uinput_ready_command = Some(command);
        }
        if let Some(mode) = env.var("VOXTYPE_OUTPUT_MODE") {
            self.mode = match mode.to_lowercase().as_str() {
                "clipboard" => OutputMode::Clipboard,
                "paste" => OutputMode::Paste,
                "file" => OutputMode::File,
                _ => OutputMode::Type,
            };
        }
        if let Some(append_text) = env.var("VOXTYPE_APPEND_TEXT") {
            self.append_text = Some(append_text);
        }
        if env
            .var("VOXTYPE_WTYPE_SHIFT_PREFIX")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
        {
            self.wtype_shift_prefix = true;
        }
        if let Some(val) = env.var("VOXTYPE_AUTO_SUBMIT") {
            self.auto_submit = crate::config::load::parse_bool_env(&val);
        }
        if let Some(val) = env.var("VOXTYPE_SHIFT_ENTER_NEWLINES") {
            self.shift_enter_newlines = crate::config::load::parse_bool_env(&val);
        }
        if let Some(val) = env.var("VOXTYPE_PRE_TYPE_DELAY") {
            if let Ok(n) = val.parse::<u32>() {
                self.pre_type_delay_ms = n;
                self.pre_type_delay_ms_explicit = true;
            }
        }
        if let Some(val) = env.var("VOXTYPE_TYPE_DELAY") {
            if let Ok(n) = val.parse::<u32>() {
                self.type_delay_ms = n;
            }
        }
        if let Some(val) = env.var("VOXTYPE_FALLBACK_TO_CLIPBOARD") {
            self.fallback_to_clipboard = crate::config::load::parse_bool_env(&val);
        }
        if let Some(val) = env.var("VOXTYPE_KEEP_UNDELIVERED_TEXT") {
            self.keep_undelivered_text = crate::config::load::parse_bool_env(&val);
        }
        if let Some(value) = env.var("VOXTYPE_DRIVER_ORDER") {
            match crate::config::load::parse_driver_order_env(&value) {
                Ok(order) => self.driver_order = Some(order),
                Err(e) => tracing::warn!("VOXTYPE_DRIVER_ORDER is ignored: {}", e),
            }
        }
        if let Some(keys) = env.var("VOXTYPE_PASTE_KEYS") {
            self.paste_keys = Some(keys);
        }
        if let Some(keys) = env.var("VOXTYPE_PASTE_KEYS_TERMINAL") {
            self.paste_keys_terminal = Some(keys);
        }
        if let Some(layout) = env.var("VOXTYPE_DOTOOL_XKB_LAYOUT") {
            self.dotool_xkb_layout = Some(layout);
        }
        if let Some(variant) = env.var("VOXTYPE_DOTOOL_XKB_VARIANT") {
            self.dotool_xkb_variant = Some(variant);
        }
        if let Some(layout) = env.var("VOXTYPE_EITYPE_XKB_LAYOUT") {
            self.eitype_xkb_layout = Some(layout);
        }
        if let Some(variant) = env.var("VOXTYPE_EITYPE_XKB_VARIANT") {
            self.eitype_xkb_variant = Some(variant);
        }
        if let Some(val) = env.var("VOXTYPE_RESTORE_CLIPBOARD") {
            self.restore_clipboard = crate::config::load::parse_bool_env(&val);
        }
        if let Some(val) = env.var("VOXTYPE_RESTORE_CLIPBOARD_DELAY_MS") {
            if let Ok(ms) = val.parse::<u32>() {
                self.restore_clipboard_delay_ms = ms;
            }
        }
        if let Some(val) = env.var("VOXTYPE_WL_IME_TYPE_TIMEOUT_MS") {
            if let Ok(ms) = val.parse::<u64>() {
                self.wl_ime_type_timeout_ms = ms;
            }
        }
        if let Some(val) = env.var("VOXTYPE_HYPRLAND_REQUIRE_ORIGINAL_WINDOW") {
            self.hyprland_require_original_window = crate::config::load::parse_bool_env(&val);
        }
        if let Some(val) = env.var("VOXTYPE_POST_PROCESS") {
            self.post_process_enabled = crate::config::load::parse_bool_env(&val);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    /// `--file-mode` parses through `FromStr` and lists `VARIANTS` in its
    /// error, so this pins both the accepted spellings and the message text.
    #[test]
    fn file_mode_parses_case_insensitively_and_lists_its_variants() {
        use strum::VariantNames;
        assert_eq!("overwrite".parse::<FileMode>(), Ok(FileMode::Overwrite));
        assert_eq!("APPEND".parse::<FileMode>(), Ok(FileMode::Append));
        assert!("bogus".parse::<FileMode>().is_err());
        assert_eq!(FileMode::VARIANTS.join(", "), "overwrite, append");
    }

    #[test]
    fn streaming_preview_file_resolves_auto_paths_and_off() {
        let cfg: Config = toml::from_str("").unwrap();
        assert_eq!(cfg.output.resolve_streaming_preview_file(), None);
        let cfg: Config = toml::from_str("[output]\nstreaming_preview_file = \"auto\"\n").unwrap();
        assert_eq!(
            cfg.output.resolve_streaming_preview_file(),
            Some(Config::runtime_dir().join("live_text"))
        );
        for off in ["", "off", "None", "disabled", "false"] {
            let output = OutputConfig {
                streaming_preview_file: Some(off.to_string()),
                ..Default::default()
            };
            assert_eq!(output.resolve_streaming_preview_file(), None, "{off}");
        }
        let output = OutputConfig {
            streaming_preview_file: Some("/run/bar/live".to_string()),
            ..Default::default()
        };
        assert_eq!(
            output.resolve_streaming_preview_file(),
            Some(PathBuf::from("/run/bar/live"))
        );
    }

    #[test]
    fn streaming_commit_reads_live_and_on_stop() {
        let cfg: Config = toml::from_str("").unwrap();
        assert_eq!(cfg.output.streaming_commit, StreamingCommit::Live);
        let cfg: Config = toml::from_str("[output]\nstreaming_commit = \"on_stop\"\n").unwrap();
        assert_eq!(cfg.output.streaming_commit, StreamingCommit::OnStop);
        assert!(toml::from_str::<Config>("[output]\nstreaming_commit = true\n").is_err());

        for (choice, commit) in STREAMING_COMMIT_CHOICES
            .iter()
            .zip([StreamingCommit::Live, StreamingCommit::OnStop])
        {
            assert_eq!(StreamingCommit::parse(choice), Some(commit));
            assert_eq!(serde_json::to_value(commit).unwrap(), *choice);
        }
        assert_eq!(
            StreamingCommit::parse(" ON_STOP\n"),
            Some(StreamingCommit::OnStop)
        );
        assert_eq!(StreamingCommit::parse("true"), None);
    }

    #[test]
    fn post_process_options_without_a_command_load_and_stay_off() {
        let cfg: Config = toml::from_str("[output.post_process]\ntrim = false\n").unwrap();
        let pp = cfg.output.post_process.as_ref().unwrap();
        assert!(!pp.trim);
        assert!(pp.fallback_on_empty);
        assert!(!pp.edit_list);
        assert!(cfg.output.active_post_process().is_none());

        let cfg: Config =
            toml::from_str("[output.post_process]\ncommand = \"cat\"\ntrim = false\n").unwrap();
        assert_eq!(cfg.output.active_post_process().unwrap().command, "cat");
        assert!(cfg.output.post_process_enabled);
    }

    #[test]
    fn post_process_enabled_false_disables_active_while_preserving_config() {
        let cfg: Config = toml::from_str(
            "[output]\npost_process_enabled = false\n[output.post_process]\ncommand = \"cat\"\n",
        )
        .unwrap();
        assert!(!cfg.output.post_process_enabled);
        assert!(cfg.output.active_post_process().is_none());
        assert_eq!(cfg.output.configured_post_process().unwrap().command, "cat");
    }

    #[test]
    fn test_parse_auto_submit_apps() {
        let toml_str = r#"
            [output]
            mode = "type"

            [output.auto_submit_apps]
            Slack = true
            kitty = false
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.output.auto_submit_apps.len(), 2);
        assert!(config.output.auto_submit_apps["Slack"]);
        assert!(!config.output.auto_submit_apps["kitty"]);
    }

    #[test]
    fn test_auto_submit_apps_defaults_empty() {
        let config: Config = toml::from_str(
            r#"
            [output]
            mode = "type"
        "#,
        )
        .unwrap();
        assert!(config.output.auto_submit_apps.is_empty());
    }

    #[test]
    fn test_resolve_auto_submit_apps_no_match() {
        let cfg = OutputConfig {
            auto_submit_apps: HashMap::from([("Slack".to_string(), true)]),
            ..OutputConfig::default()
        };
        assert_eq!(cfg.resolve_auto_submit_apps("kitty", "zsh"), None);
    }

    #[test]
    fn test_resolve_auto_submit_apps_class_match() {
        let cfg = OutputConfig {
            auto_submit_apps: HashMap::from([
                ("Slack".to_string(), true),
                ("kitty".to_string(), false),
            ]),
            ..OutputConfig::default()
        };
        assert_eq!(cfg.resolve_auto_submit_apps("Slack", "channel"), Some(true));
        assert_eq!(cfg.resolve_auto_submit_apps("kitty", "zsh"), Some(false));
    }

    #[test]
    fn test_resolve_auto_submit_apps_case_insensitive() {
        let cfg = OutputConfig {
            auto_submit_apps: HashMap::from([("slack".to_string(), true)]),
            ..OutputConfig::default()
        };
        assert_eq!(cfg.resolve_auto_submit_apps("SLACK", ""), Some(true));
    }

    #[test]
    fn test_resolve_auto_submit_apps_title_match() {
        let cfg = OutputConfig {
            auto_submit_apps: HashMap::from([("todo.md".to_string(), false)]),
            ..OutputConfig::default()
        };
        assert_eq!(
            cfg.resolve_auto_submit_apps("kitty", "TODO.md - nvim"),
            Some(false)
        );
    }

    #[test]
    fn test_resolve_auto_submit_apps_longest_pattern_wins() {
        let cfg = OutputConfig {
            auto_submit_apps: HashMap::from([
                ("kitty".to_string(), false),
                ("config.toml".to_string(), true),
            ]),
            ..OutputConfig::default()
        };
        assert_eq!(
            cfg.resolve_auto_submit_apps("kitty", "config.toml - nvim"),
            Some(true)
        );
        assert_eq!(cfg.resolve_auto_submit_apps("kitty", "zsh"), Some(false));
    }

    #[test]
    fn test_resolve_auto_submit_apps_tie_break_is_deterministic() {
        let cfg = OutputConfig {
            auto_submit_apps: HashMap::from([
                ("discord".to_string(), true),
                ("firefox".to_string(), false),
            ]),
            ..OutputConfig::default()
        };
        assert_eq!(
            cfg.resolve_auto_submit_apps("firefox", "Discord | #general"),
            Some(false)
        );

        let cfg = OutputConfig {
            auto_submit_apps: HashMap::from([("ab".to_string(), true), ("ac".to_string(), false)]),
            ..OutputConfig::default()
        };
        for _ in 0..20 {
            assert_eq!(cfg.resolve_auto_submit_apps("abac", ""), Some(true));
        }
    }

    #[test]
    fn test_parse_auto_submit() {
        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"
            auto_submit = true
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert!(config.output.auto_submit);
    }

    #[test]
    fn test_parse_auto_submit_defaults_false() {
        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert!(!config.output.auto_submit);
    }

    #[test]
    fn test_output_driver_from_str() {
        assert_eq!(
            "wtype".parse::<OutputDriver>().unwrap(),
            OutputDriver::Wtype
        );
        assert_eq!(
            "dotool".parse::<OutputDriver>().unwrap(),
            OutputDriver::Dotool
        );
        assert_eq!(
            "xdotool".parse::<OutputDriver>().unwrap(),
            OutputDriver::Xdotool
        );
        assert_eq!(
            "KWtype".parse::<OutputDriver>().unwrap(),
            OutputDriver::Kwtype
        );
        assert_eq!(
            "kwin-type".parse::<OutputDriver>().unwrap(),
            OutputDriver::KwinType
        );
        assert_eq!(
            "KWinType".parse::<OutputDriver>().unwrap(),
            OutputDriver::KwinType
        );
        assert_eq!(
            "wl-ime-type".parse::<OutputDriver>().unwrap(),
            OutputDriver::WlImeType
        );
        assert_eq!(
            "WlImeType".parse::<OutputDriver>().unwrap(),
            OutputDriver::WlImeType
        );
        assert_eq!(
            "ydotool".parse::<OutputDriver>().unwrap(),
            OutputDriver::Ydotool
        );
        assert_eq!(
            "clipboard".parse::<OutputDriver>().unwrap(),
            OutputDriver::Clipboard
        );
        assert_eq!(
            "xclip".parse::<OutputDriver>().unwrap(),
            OutputDriver::Xclip
        );
        // Case insensitive
        assert_eq!(
            "WTYPE".parse::<OutputDriver>().unwrap(),
            OutputDriver::Wtype
        );
        assert_eq!(
            "Ydotool".parse::<OutputDriver>().unwrap(),
            OutputDriver::Ydotool
        );
        assert_eq!(
            "XCLIP".parse::<OutputDriver>().unwrap(),
            OutputDriver::Xclip
        );
        // Invalid
        assert!("invalid".parse::<OutputDriver>().is_err());
    }

    #[test]
    fn test_output_driver_display() {
        assert_eq!(OutputDriver::Wtype.to_string(), "wtype");
        assert_eq!(OutputDriver::Dotool.to_string(), "dotool");
        assert_eq!(OutputDriver::Xdotool.to_string(), "xdotool");
        assert_eq!(OutputDriver::Kwtype.to_string(), "kwtype");
        assert_eq!(OutputDriver::KwinType.to_string(), "kwin-type");
        assert_eq!(OutputDriver::WlImeType.to_string(), "wl-ime-type");
        assert_eq!(OutputDriver::Ydotool.to_string(), "ydotool");
        assert_eq!(OutputDriver::Clipboard.to_string(), "clipboard");
        assert_eq!(OutputDriver::Xclip.to_string(), "xclip");
    }

    #[test]
    fn test_parse_driver_order_from_toml() {
        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"
            driver_order = ["ydotool", "wtype", "clipboard"]
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        let driver_order = config.output.driver_order.unwrap();
        assert_eq!(driver_order.len(), 3);
        assert_eq!(driver_order[0], OutputDriver::Ydotool);
        assert_eq!(driver_order[1], OutputDriver::Wtype);
        assert_eq!(driver_order[2], OutputDriver::Clipboard);
    }

    #[test]
    fn test_restore_clipboard_defaults() {
        let config = Config::default();
        assert!(!config.output.restore_clipboard);
        assert_eq!(config.output.restore_clipboard_delay_ms, 200);
    }

    #[test]
    fn test_return_to_start_window_defaults() {
        let config = Config::default();
        assert!(!config.output.return_to_start_window);
        assert_eq!(config.output.focus_restore_delay_ms, 50);
    }

    #[test]
    fn test_wl_ime_type_config_defaults_and_deserialization() {
        let default_cfg = Config::default();
        assert_eq!(default_cfg.output.wl_ime_type_timeout_ms, 2000);

        let toml_str = r#"
            [output]
            mode = "type"
            driver_order = ["wl-ime-type", "clipboard"]
            wl_ime_type_timeout_ms = 1250
        "#;
        let cfg: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(
            cfg.output.driver_order,
            Some(vec![OutputDriver::WlImeType, OutputDriver::Clipboard])
        );
        assert_eq!(cfg.output.wl_ime_type_timeout_ms, 1250);
    }

    #[test]
    fn test_hyprland_require_original_window_defaults_and_deserialization() {
        let default_cfg = Config::default();
        assert!(!default_cfg.output.hyprland_require_original_window);

        let toml_str = r#"
            [output]
            mode = "paste"
            hyprland_require_original_window = true
        "#;
        let cfg: Config = toml::from_str(toml_str).unwrap();
        assert!(cfg.output.hyprland_require_original_window);
    }

    #[test]
    fn test_return_to_start_window_deserialization() {
        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 30

            [whisper]
            model = "base.en"

            [output]
            mode = "type"
            return_to_start_window = true
            focus_restore_delay_ms = 120
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert!(config.output.return_to_start_window);
        assert_eq!(config.output.focus_restore_delay_ms, 120);
    }

    #[test]
    fn test_restore_clipboard_deserialization() {
        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 30

            [whisper]
            model = "base.en"

            [output]
            mode = "paste"
            restore_clipboard = true
            restore_clipboard_delay_ms = 500
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert!(config.output.restore_clipboard);
        assert_eq!(config.output.restore_clipboard_delay_ms, 500);
    }

    #[test]
    fn test_restore_clipboard_missing_uses_defaults() {
        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 30

            [whisper]
            model = "base.en"

            [output]
            mode = "paste"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert!(!config.output.restore_clipboard);
        assert_eq!(config.output.restore_clipboard_delay_ms, 200);
    }

    #[test]
    fn test_parse_driver_order_from_config() {
        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"
            driver_order = ["ydotool", "wtype", "clipboard"]
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        let driver_order = config.output.driver_order.unwrap();
        assert_eq!(driver_order.len(), 3);
        assert_eq!(driver_order[0], OutputDriver::Ydotool);
        assert_eq!(driver_order[1], OutputDriver::Wtype);
        assert_eq!(driver_order[2], OutputDriver::Clipboard);
    }

    #[test]
    fn test_driver_order_not_set_by_default() {
        let config = Config::default();
        assert!(config.output.driver_order.is_none());
    }

    #[test]
    fn test_parse_config_without_driver_order() {
        // Ensure backwards compatibility - config without driver_order should work
        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert!(config.output.driver_order.is_none());
    }

    #[test]
    fn test_parse_single_driver_order() {
        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"
            driver_order = ["ydotool"]
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        let driver_order = config.output.driver_order.unwrap();
        assert_eq!(driver_order.len(), 1);
        assert_eq!(driver_order[0], OutputDriver::Ydotool);
    }

    #[test]
    fn test_effective_paste_delay_distinguishes_omitted_from_explicit_zero() {
        let mut output = OutputConfig::default();
        assert_eq!(output.effective_paste_delay_ms(), 20);

        output.pre_type_delay_ms = 0;
        output.pre_type_delay_ms_explicit = true;
        assert_eq!(output.effective_paste_delay_ms(), 0);

        output.pre_type_delay_ms = 50;
        output.pre_type_delay_ms_explicit = true;
        assert_eq!(output.effective_paste_delay_ms(), 50);

        let legacy = OutputConfig {
            wtype_delay_ms: 75,
            ..Default::default()
        };
        assert_eq!(legacy.effective_paste_delay_ms(), 75);
    }
}
