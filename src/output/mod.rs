//! Text output module
//!
//! Provides text output via keyboard simulation or clipboard.
//!
//! Fallback chain for `mode = "type"`:
//!
//! Linux:
//! 1. wtype - Wayland-native via virtual-keyboard protocol, best Unicode/CJK support, no daemon needed
//! 2. eitype - Wayland via libei/EI protocol, works on GNOME/KDE (no virtual-keyboard support)
//! 3. dotool - Works on X11/Wayland/TTY, supports keyboard layouts, no daemon needed
//! 4. ydotool - Works on X11/Wayland/TTY, requires daemon
//! 5. clipboard (wl-copy) - Wayland clipboard fallback
//! 6. xclip - X11 clipboard fallback
//!
//! macOS:
//! 1. cgevent - Native CGEvent API for keyboard simulation (best performance)
//! 2. osascript - AppleScript fallback
//! 3. pbcopy - Native macOS clipboard
//!
//! Paste mode (clipboard + Ctrl+V) helps with system with non US keyboard layouts.
//!
//! The `focus` submodule implements `output.return_to_start_window`: it
//! remembers the window that had keyboard focus when recording started and
//! re-focuses it right before text output (fail-safe; inactive on compositors
//! with no supported focused-window query).

pub mod active_window;
#[cfg(target_os = "macos")]
pub mod cgevent;
pub mod clipboard;
pub(crate) mod clipboard_restore;
pub mod deferred_notice;
pub mod dotool;
pub mod eitype;
pub mod fallback;
pub mod fcitx5;
pub mod focus;
pub mod hyprland;
#[cfg(all(feature = "portal", not(target_os = "macos")))]
pub mod portal;
// modifier_guard is evdev-based; macOS has its own osascript modifier handling.
pub mod kwin_type;
pub mod kwtype;
pub mod macos_paste;
#[cfg(target_os = "linux")]
pub mod modifier_guard;
#[cfg(target_os = "macos")]
pub mod osascript;
pub mod paste;
#[cfg(target_os = "macos")]
pub mod pbcopy;
pub mod post_process;
pub mod preview;
pub mod session;
pub mod streaming;
#[cfg(target_os = "linux")]
pub mod uinput;
#[cfg(target_os = "linux")]
pub mod wayland_clipboard;
pub mod wl_ime_type;
pub mod wtype;
pub mod xclip;
pub mod xdotool;
pub mod ydotool;

pub use streaming::StreamingSession;

use crate::config::{OutputConfig, OutputDriver};
use crate::error::OutputError;
use std::borrow::Cow;
use std::fs;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::PathBuf;
use std::process::{Output, Stdio};
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};

/// Whether `name` is an executable on `PATH`. Looked up in-process: forking
/// `which` for each tool cost tens of milliseconds on every dictation.
pub(crate) fn on_path(name: &str) -> bool {
    which::which(name).is_ok()
}

/// Find the ydotool daemon socket by checking known locations.
///
/// Fedora places the socket at `/tmp/.ydotool_socket`, while the ydotool CLI
/// defaults to `$XDG_RUNTIME_DIR/.ydotool_socket`. Without setting `YDOTOOL_SOCKET`
/// explicitly, ydotool commands fail on distros that use a non-default path.
///
/// Search order:
/// 1. `$YDOTOOL_SOCKET` env var (user override)
/// 2. `$XDG_RUNTIME_DIR/.ydotool_socket` (ydotool CLI default)
/// 3. `/tmp/.ydotool_socket` (Fedora / systemd-wide service)
/// 4. `/run/user/$UID/.ydotool_socket` (fallback if XDG_RUNTIME_DIR unset)
pub fn find_ydotool_socket() -> Option<PathBuf> {
    let candidates: Vec<PathBuf> = {
        let mut paths = Vec::new();

        // 1. Explicit env override
        if let Ok(val) = std::env::var("YDOTOOL_SOCKET") {
            paths.push(PathBuf::from(val));
        }

        // 2. XDG_RUNTIME_DIR (ydotool CLI default)
        if let Ok(xdg) = std::env::var("XDG_RUNTIME_DIR") {
            paths.push(PathBuf::from(xdg).join(".ydotool_socket"));
        }

        // 3. /tmp (Fedora systemd-wide ydotoold)
        paths.push(PathBuf::from("/tmp/.ydotool_socket"));

        // 4. /run/user/$UID fallback
        let uid = unsafe { libc::getuid() };
        paths.push(PathBuf::from(format!("/run/user/{}/.ydotool_socket", uid)));

        paths
    };

    let expected_uid = unsafe { libc::geteuid() };
    for path in &candidates {
        if let Ok(meta) = fs::symlink_metadata(path) {
            let trusted_owner = meta.uid() == expected_uid || meta.uid() == 0;
            if meta.file_type().is_socket() && trusted_owner {
                tracing::debug!("Found trusted ydotool socket at {}", path.display());
                return Some(path.clone());
            }
            tracing::warn!(
                "Ignoring untrusted ydotool socket candidate {} (uid {}, mode {:o})",
                path.display(),
                meta.uid(),
                meta.mode()
            );
        }
    }

    tracing::debug!(
        "No ydotool socket found in: {}",
        candidates
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
    None
}

/// `text` as the output methods receive it from [`deliver_with_fallback`].
///
/// History records what was delivered, not what was about to be. Callers
/// that only know the text they asked to deliver (the streaming path, which
/// delivers in pieces) use this rather than repeating the rules. A
/// successful delivery also reports it directly, in [`Delivered::text`].
/// Writing to a file does not go through here and is not changed.
///
/// Normalize Unicode curly quotes to ASCII equivalents.
///
/// Whisper sometimes outputs curly/smart quotes which can cause issues with
/// keyboard simulation tools (wtype, dotool, ydotool). This function converts
/// them to standard ASCII quotes to prevent unexpected line breaks or other
/// typing artifacts.
pub fn delivered_form(text: &str) -> Cow<'_, str> {
    normalize_quotes(text)
}

fn normalize_quotes(text: &str) -> Cow<'_, str> {
    // Quick check to avoid allocation if no normalization needed
    let needs_normalization = text.chars().any(|c| {
        matches!(
            c,
            '\u{2018}'  // LEFT SINGLE QUOTATION MARK
            | '\u{2019}'  // RIGHT SINGLE QUOTATION MARK (curly apostrophe)
            | '\u{201B}'  // SINGLE HIGH-REVERSED-9 QUOTATION MARK
            | '\u{2032}'  // PRIME
            | '\u{201C}'  // LEFT DOUBLE QUOTATION MARK
            | '\u{201D}'  // RIGHT DOUBLE QUOTATION MARK
            | '\u{201F}'  // DOUBLE HIGH-REVERSED-9 QUOTATION MARK
            | '\u{2033}' // DOUBLE PRIME
        )
    });

    if !needs_normalization {
        return Cow::Borrowed(text);
    }

    Cow::Owned(
        text.chars()
            .map(|c| match c {
                // Single quotes/apostrophes -> ASCII apostrophe
                '\u{2018}' | '\u{2019}' | '\u{201B}' | '\u{2032}' => '\'',
                // Double quotes -> ASCII double quote
                '\u{201C}' | '\u{201D}' | '\u{201F}' | '\u{2033}' => '"',
                other => other,
            })
            .collect(),
    )
}

/// Path to the voxtype symlink
const VOXTYPE_BIN: &str = "/usr/lib/voxtype/voxtype";

/// Check if the active binary is a Parakeet build
pub fn is_parakeet_binary_active() -> bool {
    if let Ok(link_target) = fs::read_link(VOXTYPE_BIN) {
        if let Some(target_name) = link_target.file_name() {
            if let Some(name) = target_name.to_str() {
                return name.contains("onnx") || name.contains("parakeet");
            }
        }
    }
    true
}

/// Get the engine icon for notifications based on configured engine
pub fn engine_icon(engine: crate::config::TranscriptionEngine) -> &'static str {
    engine.info().icon
}

/// Validate notification urgency, falling back to "normal" for unknown values.
///
/// notify-send only accepts "low", "normal", or "critical".
pub fn sanitize_urgency(urgency: &str) -> &str {
    match urgency {
        "low" | "normal" | "critical" => urgency,
        _ => "normal",
    }
}

/// Send a transcription notification with optional engine icon
pub async fn send_transcription_notification(
    text: &str,
    original: Option<&str>,
    show_engine_icon: bool,
    engine: crate::config::TranscriptionEngine,
    urgency: &str,
) {
    send_transcription_notification_titled(
        text,
        original,
        show_engine_icon,
        engine,
        urgency,
        "Transcribed",
    )
    .await;
}

/// Send a transcription notification under `label` ("Transcribed", or a
/// label saying the text is on the clipboard after a fallback).
pub async fn send_transcription_notification_titled(
    text: &str,
    original: Option<&str>,
    show_engine_icon: bool,
    engine: crate::config::TranscriptionEngine,
    urgency: &str,
    label: &str,
) {
    use crate::text::diff;

    // When cleanup changed the transcription, show *what* it changed rather
    // than only the result: deletions struck through, replacements coloured.
    // Falls back to a plain preview when nothing changed, or when the
    // notification server does not parse markup.
    let changed = original
        .map(|o| o.split_whitespace().ne(text.split_whitespace()))
        .unwrap_or(false);

    let (body, edits) = if changed {
        let markup = crate::notification::body_markup().await;
        let spans = diff::word_diff(original.unwrap_or_default(), text);
        (
            diff::render_for_notification(&spans, markup, 160),
            diff::edit_count(&spans),
        )
    } else {
        // Truncate preview for notification (use chars() to handle multi-byte UTF-8)
        let preview = if text.chars().count() > 80 {
            format!("{}...", text.chars().take(80).collect::<String>())
        } else {
            text.to_string()
        };
        (preview, 0)
    };
    let preview = body;

    let mut title = if show_engine_icon {
        format!("{} {}", engine_icon(engine), label)
    } else {
        label.to_string()
    };
    if edits > 0 {
        title.push_str(&format!(
            " \u{270e} {} edit{}",
            edits,
            if edits == 1 { "" } else { "s" }
        ));
    }

    // Through the notification module rather than straight to notify-send:
    // that module owns the --replace-id bookkeeping that keeps every Voxtype
    // notification in a single slot, and a notification posted from here
    // stacks beside the daemon's instead of replacing it ([#532]).
    crate::notification::send_status(
        &title,
        &preview,
        urgency,
        crate::notification::Lifetime::Millis(3000),
    )
    .await;
}

/// Trait for text output implementations
#[async_trait::async_trait]
#[allow(
    clippy::double_must_use,
    reason = "async_trait adds #[must_use] to methods returning must-use futures"
)]
pub trait TextOutput: Send + Sync {
    /// Output text (type it or copy to clipboard)
    async fn output(&self, text: &str) -> Result<(), OutputError>;

    /// Check if this output method is available
    async fn is_available(&self) -> bool;

    /// Human-readable name for logging
    fn name(&self) -> &'static str;

    /// Legacy command-line typing tools need ASCII quote normalization.
    fn normalize_quotes(&self) -> bool {
        true
    }

    /// A native backend can keep streaming corrections on its own device.
    async fn backspace(&self, _count: usize) -> Option<Result<usize, OutputError>> {
        None
    }
}

/// Default driver order for type mode. New drivers (xdotool, kwtype) are opt-in
/// through `driver_order` and never added here, so an upgrade does not
/// change which driver types a user's text.
#[cfg(not(target_os = "macos"))]
const DEFAULT_DRIVER_ORDER: &[OutputDriver] = &[
    OutputDriver::Wtype,
    OutputDriver::Eitype,
    OutputDriver::Dotool,
    OutputDriver::Ydotool,
    OutputDriver::Clipboard,
    OutputDriver::Xclip,
];

/// Create a TextOutput implementation for a specific driver
#[cfg(not(target_os = "macos"))]
fn create_driver_output(
    driver: OutputDriver,
    config: &OutputConfig,
    pre_type_delay_ms: u32,
) -> Option<Box<dyn TextOutput>> {
    Some(match driver {
        OutputDriver::Uinput => {
            #[cfg(target_os = "linux")]
            {
                Box::new(uinput::UinputOutput::new(config, None))
            }
            #[cfg(not(target_os = "linux"))]
            unreachable!("uinput requires Linux");
        }
        OutputDriver::Wtype => Box::new(wtype::WtypeOutput::new(
            config.auto_submit,
            config.append_text.clone(),
            config.type_delay_ms,
            pre_type_delay_ms,
            config.shift_enter_newlines,
            config.wtype_shift_prefix,
        )),
        OutputDriver::Eitype => Box::new(eitype::EitypeOutput::new(
            config.auto_submit,
            config.append_text.clone(),
            config.type_delay_ms,
            pre_type_delay_ms,
            config.shift_enter_newlines,
            config.eitype_xkb_layout.clone(),
            config.eitype_xkb_variant.clone(),
        )),
        #[cfg(feature = "portal")]
        OutputDriver::Portal => Box::new(portal::PortalOutput::new(
            config.auto_submit,
            config.append_text.clone(),
            config.type_delay_ms,
            pre_type_delay_ms,
            config.shift_enter_newlines,
        )),
        OutputDriver::Dotool => Box::new(dotool::DotoolOutput::new(
            config.type_delay_ms,
            pre_type_delay_ms,
            config.auto_submit,
            config.append_text.clone(),
            config.dotool_xkb_layout.clone(),
            config.dotool_xkb_variant.clone(),
            config.shift_enter_newlines,
        )),
        OutputDriver::Xdotool => Box::new(xdotool::XdotoolOutput::new(
            config.type_delay_ms,
            pre_type_delay_ms,
            config.auto_submit,
            config.append_text.clone(),
        )),
        OutputDriver::Kwtype => Box::new(kwtype::KwtypeOutput::new(
            config.type_delay_ms,
            pre_type_delay_ms,
            config.auto_submit,
            config.append_text.clone(),
            config.shift_enter_newlines,
        )),
        OutputDriver::KwinType => Box::new(kwin_type::KwinTypeOutput::new(
            pre_type_delay_ms,
            config.auto_submit,
            config.append_text.clone(),
            config.shift_enter_newlines,
        )),
        OutputDriver::Ydotool => Box::new(ydotool::YdotoolOutput::new(
            config.type_delay_ms,
            pre_type_delay_ms,
            config.auto_submit,
            config.shift_enter_newlines,
            config.append_text.clone(),
        )),
        OutputDriver::Clipboard => {
            Box::new(clipboard::ClipboardOutput::new(config.append_text.clone()))
        }
        OutputDriver::Xclip => Box::new(xclip::XclipOutput::new(config.append_text.clone())),
        OutputDriver::Fcitx5 => Box::new(fcitx5::Fcitx5Output::new(
            config.auto_submit,
            config.append_text.clone(),
        )),
        OutputDriver::WlImeType => Box::new(wl_ime_type::WlImeTypeOutput::new(
            pre_type_delay_ms,
            config.auto_submit,
            config.append_text.clone(),
            config.wl_ime_type_timeout_ms,
        )),
        // Paste-only; type_mode_driver_order drops it before this point.
        OutputDriver::Hyprland => return None,
    })
}

/// The drivers type mode runs. `hyprland` only sends the paste keystroke
/// and cannot type text, so it is dropped here.
///
/// `None` means no order was set, and type mode uses [`DEFAULT_DRIVER_ORDER`].
/// `Some` means an order was set, including `Some([])` when every entry was
/// paste-only. An empty vec is not turned back into the default chain: that
/// would re-enable drivers the user left out (#1308).
#[cfg(not(target_os = "macos"))]
fn type_mode_driver_order(configured: Option<&[OutputDriver]>) -> Option<Vec<OutputDriver>> {
    let configured = configured?;
    let typing: Vec<OutputDriver> = configured
        .iter()
        .copied()
        .filter(|d| d.types_text())
        .collect();
    if typing.len() < configured.len() {
        tracing::debug!(
            "driver_order: hyprland only applies to mode = \"paste\"; skipped for typing"
        );
    }
    Some(typing)
}

/// Factory function that returns a fallback chain of output methods
pub fn create_output_chain(config: &OutputConfig) -> Vec<Box<dyn TextOutput>> {
    create_output_chain_inner(config, None, None)
}

/// Factory function that returns a fallback chain of output methods, carrying
/// the window pinned at recording start for the opt-in Hyprland paste guard.
pub fn create_output_chain_for_window(
    config: &OutputConfig,
    start_window: Option<&focus::PinnedWindow>,
) -> Vec<Box<dyn TextOutput>> {
    create_output_chain_inner(config, None, start_window)
}

/// Factory function that returns a fallback chain of output methods with an optional driver override
pub fn create_output_chain_with_override(
    config: &OutputConfig,
    driver_override: Option<&[OutputDriver]>,
) -> Vec<Box<dyn TextOutput>> {
    create_output_chain_inner(config, driver_override, None)
}

fn create_output_chain_inner(
    config: &OutputConfig,
    driver_override: Option<&[OutputDriver]>,
    start_window: Option<&focus::PinnedWindow>,
) -> Vec<Box<dyn TextOutput>> {
    let mut chain: Vec<Box<dyn TextOutput>> = Vec::new();
    #[cfg(target_os = "macos")]
    let _ = (driver_override, start_window);

    // Get effective pre_type_delay_ms (handles deprecated wtype_delay_ms)
    let pre_type_delay_ms = config.effective_pre_type_delay_ms();

    match config.mode {
        crate::config::OutputMode::Type => {
            #[cfg(target_os = "macos")]
            {
                // macOS: Primary - CGEvent (native API, best performance)
                // driver_order not yet supported on macOS
                let show_notification = config.notification.on_transcription;
                chain.push(Box::new(cgevent::CGEventOutput::new(
                    config.type_delay_ms,
                    pre_type_delay_ms,
                    show_notification,
                    config.auto_submit,
                    config.append_text.clone(),
                )));

                // Fallback 1: osascript (AppleScript, works without CGEvent permissions)
                chain.push(Box::new(osascript::OsascriptOutput::new(
                    false, // notification already handled by primary
                    config.auto_submit,
                    pre_type_delay_ms,
                    config.append_text.clone(),
                )));

                // Fallback 2: pbcopy for clipboard
                if config.fallback_to_clipboard {
                    chain.push(Box::new(pbcopy::PbcopyOutput::new(
                        false,
                        config.append_text.clone(),
                    )));
                }
            }

            #[cfg(not(target_os = "macos"))]
            {
                // Determine driver order: CLI override > config > default.
                // An explicit order that filters to nothing stays empty.
                // Only an unset order uses the default chain.
                let explicit_order = driver_override.or(config.driver_order.as_deref());
                let custom = type_mode_driver_order(explicit_order);
                let driver_order: &[OutputDriver] = match custom.as_deref() {
                    Some(order) => order,
                    None => DEFAULT_DRIVER_ORDER,
                };

                // Native output is deliberately exclusive: a failed or partial
                // delivery must never retry through a clipboard or another keyboard.
                if driver_order.contains(&OutputDriver::Uinput) {
                    #[cfg(target_os = "linux")]
                    {
                        let reason = (driver_order != [OutputDriver::Uinput]).then(|| {
                            "uinput must be the only entry in output.driver_order".to_string()
                        });
                        return vec![Box::new(uinput::UinputOutput::new(config, reason))];
                    }
                    #[cfg(not(target_os = "linux"))]
                    return Vec::new();
                }

                if let Some(custom_order) = custom.as_deref().filter(|order| !order.is_empty()) {
                    tracing::info!(
                        "Using custom driver order: {}",
                        custom_order
                            .iter()
                            .map(|d| d.to_string())
                            .collect::<Vec<_>>()
                            .join(" -> ")
                    );
                }

                for driver in driver_order.iter() {
                    chain.extend(create_driver_output(*driver, config, pre_type_delay_ms));
                }

                // `fallback_to_clipboard` copies the transcript. It must not
                // synthesize Ctrl+V into whichever window is focused (#1308).
                // An explicit order with no typing driver left also copies,
                // instead of widening to DEFAULT_DRIVER_ORDER.
                let no_typing_driver_left = custom.as_ref().is_some_and(|order| order.is_empty());
                let clipboard_already_in_chain = driver_order.contains(&OutputDriver::Clipboard);
                if !clipboard_already_in_chain
                    && (no_typing_driver_left
                        || (config.fallback_to_clipboard && explicit_order.is_some()))
                {
                    if no_typing_driver_left {
                        tracing::debug!(
                            "driver_order left no typing driver; copying to the clipboard \
                             instead of the default chain"
                        );
                    }
                    chain.push(Box::new(clipboard::ClipboardOutput::new(
                        config.append_text.clone(),
                    )));
                }
            }
        }
        crate::config::OutputMode::Clipboard => {
            #[cfg(target_os = "macos")]
            chain.push(Box::new(pbcopy::PbcopyOutput::new(
                config.notification.on_transcription,
                config.append_text.clone(),
            )));

            #[cfg(not(target_os = "macos"))]
            {
                // Clipboard with X11 fallback: wl-copy first, then xclip
                chain.push(Box::new(clipboard::ClipboardOutput::new(
                    config.append_text.clone(),
                )));
                chain.push(Box::new(xclip::XclipOutput::new(
                    config.append_text.clone(),
                )));
            }
        }
        crate::config::OutputMode::Paste => {
            // Paste mode: clipboard + simulated paste keystroke.
            #[cfg(target_os = "macos")]
            {
                let _ = start_window;
                chain.push(Box::new(macos_paste::MacosPasteOutput::new(
                    config.auto_submit,
                    config.append_text.clone(),
                    config.paste_keys.clone(),
                    config.effective_paste_delay_ms(),
                    config.restore_clipboard,
                    config.restore_clipboard_delay_ms,
                )));
            }
            #[cfg(not(target_os = "macos"))]
            chain.push(Box::new(
                paste::PasteOutput::new(
                    config.auto_submit,
                    config.append_text.clone(),
                    config.paste_keys.clone(),
                    config.paste_keys_terminal.clone(),
                    config.driver_order.clone(),
                    config.type_delay_ms,
                    config.effective_paste_delay_ms(),
                    config.restore_clipboard,
                    config.restore_clipboard_delay_ms,
                )
                .with_hyprland_original_window(
                    config.hyprland_require_original_window,
                    start_window
                        .and_then(focus::PinnedWindow::hyprland_address)
                        .map(str::to_string),
                ),
            ));

            // The modifier-release guard (wait_for_modifier_release) skips
            // keystroke-synthesizing methods -- including paste -- when a
            // modifier is still held after the timeout, falling through to
            // clipboard-only methods. Without a clipboard fallback here the
            // transcription would be dropped entirely even though the user is
            // notified that it was "copied to clipboard". Mirror Type mode's
            // fallback_to_clipboard behavior so the text still reaches the
            // user's clipboard. Also keep a clipboard fallback when the
            // Hyprland original-window guard is on so a modifier timeout leaves
            // the transcript on the clipboard.
            #[cfg(target_os = "macos")]
            if config.fallback_to_clipboard {
                chain.push(Box::new(pbcopy::PbcopyOutput::new(
                    false,
                    config.append_text.clone(),
                )));
            }
            #[cfg(not(target_os = "macos"))]
            if config.fallback_to_clipboard || config.hyprland_require_original_window {
                chain.push(Box::new(clipboard::ClipboardOutput::new(
                    config.append_text.clone(),
                )));
                chain.push(Box::new(xclip::XclipOutput::new(
                    config.append_text.clone(),
                )));
            }
        }
        crate::config::OutputMode::File => {
            // The daemon writes the file itself before reaching the output
            // chain, so with a file_path this chain only backs the startup
            // log. Warn only when there is genuinely nowhere to write.
            if file_mode_lacks_path(config) {
                tracing::warn!(
                    "Output mode is 'file' but no file_path configured. Falling back to clipboard."
                );
            }
            chain.push(Box::new(clipboard::ClipboardOutput::new(
                config.append_text.clone(),
            )));
        }
    }

    chain
}

/// True when mode = "file" has no file_path to write to, so the output
/// chain's clipboard fallback is what actually delivers the text.
fn file_mode_lacks_path(config: &OutputConfig) -> bool {
    config.mode == crate::config::OutputMode::File && config.file_path.is_none()
}

/// Append configured trailing text (e.g. a separating space) to non-empty output.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn apply_append_text<'a>(
    text: &'a str,
    append_text: Option<&str>,
) -> std::borrow::Cow<'a, str> {
    match append_text {
        Some(append) if !append.is_empty() => std::borrow::Cow::Owned(format!("{text}{append}")),
        _ => std::borrow::Cow::Borrowed(text),
    }
}

/// How long to keep reading a shell command's output once the shell itself
/// has exited. Whatever the command printed is in the pipe by then; the grace
/// only bounds the wait on a background process (`wl-copy` serving the
/// clipboard, a model server started with `&`) that inherited the pipe and
/// keeps it open.
pub(crate) const PIPE_DRAIN_GRACE: Duration = Duration::from_millis(100);

/// Like `Child::wait_with_output`, but done when the shell exits rather than
/// when its stdout/stderr pipes close. A command that leaves a process in the
/// background would otherwise hold the caller until that process exits.
pub(crate) async fn wait_for_shell_output(mut child: Child) -> std::io::Result<Output> {
    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();

    let status = {
        // Read both pipes while waiting, so a chatty command can't fill one
        // and block. Read errors only cut the captured output short.
        let drain = async {
            let out = async {
                if let Some(pipe) = stdout_pipe.as_mut() {
                    let _ = pipe.read_to_end(&mut stdout).await;
                }
            };
            let err = async {
                if let Some(pipe) = stderr_pipe.as_mut() {
                    let _ = pipe.read_to_end(&mut stderr).await;
                }
            };
            tokio::join!(out, err);
        };
        let wait = child.wait();
        tokio::pin!(drain, wait);

        tokio::select! {
            status = &mut wait => {
                let _ = tokio::time::timeout(PIPE_DRAIN_GRACE, &mut drain).await;
                status?
            }
            () = &mut drain => (&mut wait).await?,
        }
    };

    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

/// Outcome passed to `post_output_command` in the `VOXTYPE_OUTPUT` environment
/// variable so hooks can distinguish real output from cleanup runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostOutputOutcome {
    Done,
    Cancelled,
    Empty,
    Error,
}

impl PostOutputOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Cancelled => "cancelled",
            Self::Empty => "empty",
            Self::Error => "error",
        }
    }
}

/// Run a shell command (for pre/post hooks)
pub async fn run_hook(command: &str, hook_name: &str) -> Result<(), String> {
    run_hook_with_env(command, hook_name, &[]).await
}

/// Run `post_output_command` with `VOXTYPE_OUTPUT` set to the outcome.
pub async fn run_post_output_hook(command: &str, outcome: PostOutputOutcome) -> Result<(), String> {
    run_hook_with_env(
        command,
        "post_output",
        &[("VOXTYPE_OUTPUT", outcome.as_str())],
    )
    .await
}

async fn run_hook_with_env(
    command: &str,
    hook_name: &str,
    extra_env: &[(&str, &str)],
) -> Result<(), String> {
    tracing::debug!("Running {} hook: {}", hook_name, command);

    let mut cmd = Command::new("sh");
    cmd.arg("-c")
        .arg(command)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    for (key, value) in extra_env {
        cmd.env(key, value);
    }

    let child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            report_hook_failure(hook_name, &format!("could not be started: {e}"));
            return Err(format!("{} hook failed to execute: {}", hook_name, e));
        }
    };
    let output = match wait_for_shell_output(child).await {
        Ok(output) => output,
        Err(e) => {
            report_hook_failure(hook_name, &format!("could not be started: {e}"));
            return Err(format!("{} hook failed to execute: {}", hook_name, e));
        }
    };

    if output.status.success() {
        tracing::info!("{} hook completed successfully", hook_name);
        deferred_notice::succeeded(&format!("hook:{hook_name}:"));
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        report_hook_failure(
            hook_name,
            &hook_failure_reason(output.status.code(), &stderr),
        );
        Err(format!("{} hook failed: {}", hook_name, stderr))
    }
}

/// What went wrong with a hook that ran, for its notice.
fn hook_failure_reason(code: Option<i32>, stderr: &str) -> String {
    let status = match code {
        Some(127) => "was not found (exit 127)".to_string(),
        Some(code) => format!("exited with code {code}"),
        None => "was killed by a signal".to_string(),
    };
    let detail = deferred_notice::detail(stderr);
    if detail.is_empty() {
        status
    } else {
        format!("{status}: {detail}")
    }
}

/// The notice for a failed hook. A failed pre/post output hook usually
/// leaves a compositor submap or similar state wrong, which the user would
/// otherwise only find out about by its side effects.
fn hook_failure_notice(hook_name: &str, reason: &str) -> deferred_notice::Notice {
    let setting = match hook_name {
        "external_trigger_stop" => "`external_trigger_stop_command` in [audio]".to_string(),
        name => format!("`{name}_command` in [output]"),
    };
    deferred_notice::Notice {
        title: format!("Voxtype: {hook_name} hook failed"),
        body: format!(
            "The {hook_name} command {reason}. The dictation itself was not affected. \
             Run the command by hand to see why, or fix {setting}."
        ),
    }
}

fn report_hook_failure(hook_name: &str, reason: &str) {
    deferred_notice::report(
        &format!("hook:{hook_name}:failed"),
        hook_failure_notice(hook_name, reason),
    );
}

/// Output configuration for the fallback chain
pub struct OutputOptions<'a> {
    /// Present only for a dictation whose history is being collected.
    pub history_context: Option<&'a crate::history::recorder::DeliveryContext>,
    pub pre_output_command: Option<&'a str>,
    pub post_output_command: Option<&'a str>,
    /// Wait for modifier keys (Ctrl/Alt/Shift/Super) to be released before
    /// invoking keystroke-synthesizing output methods.
    pub wait_for_modifier_release: bool,
    /// Maximum time to wait for modifier release before skipping keystroke
    /// methods and falling through to clipboard-only methods.
    pub modifier_release_timeout: std::time::Duration,
}

/// Output methods that synthesize keystrokes the compositor can interpret as
/// keybindings when modifiers are held. Used to filter the chain when the
/// modifier-release wait times out.
fn is_keystroke_method(name: &str) -> bool {
    matches!(
        name,
        "uinput"
            | "wtype"
            | "eitype"
            | "dotool"
            | "xdotool"
            | "kwtype"
            | "kwin-type"
            | "ydotool"
            | "portal"
            | "cgevent (macOS native)"
            | "osascript (macOS)"
    ) || name.starts_with("paste")
}

/// True when any method in the chain synthesizes keystrokes, so the
/// modifier-release guard has something to protect. Clipboard-only chains
/// (clipboard mode, or a `driver_order` of clipboard drivers) never press a
/// key, and building the guard costs hundreds of milliseconds on hosts with
/// many input devices (#543), so they skip it.
#[cfg(target_os = "linux")]
fn chain_synthesizes_keystrokes<'a>(names: impl IntoIterator<Item = &'a str>) -> bool {
    names.into_iter().any(is_keystroke_method)
}

/// Try each output method in the chain until one succeeds
/// Pre/post output commands are run before and after typing (for compositor integration).
pub async fn output_with_fallback(
    chain: &[Box<dyn TextOutput>],
    text: &str,
    options: OutputOptions<'_>,
) -> Result<(), OutputError> {
    output_with_fallback_report(chain, text, options)
        .await
        .1
        .map(|_| ())
}

/// Whether streaming output can use this output config. Streaming types
/// partial text and corrects it with BackSpace key presses, which input-method
/// drivers (`fcitx5`, `wl-ime-type`) can't do: they never press keys, and with
/// no text field focused each partial would land on the clipboard by itself.
/// With either in the driver order, dictation runs in batch mode instead.
pub fn supports_streaming(config: &OutputConfig) -> bool {
    !(config.mode == crate::config::OutputMode::Type
        && config.driver_order.as_deref().is_some_and(|order| {
            order.contains(&OutputDriver::Fcitx5) || order.contains(&OutputDriver::WlImeType)
        }))
}

/// Output methods that only put the text on the clipboard.
pub(super) fn is_clipboard_method(name: &str) -> bool {
    name.starts_with("clipboard")
}

/// How text that made it out of the chain was delivered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Delivery {
    /// Delivered the configured way (typed, or copied when that's the mode).
    #[default]
    Delivered,
    /// Copied to the clipboard because the input method found no text field
    /// with focus.
    CopiedNoTextField,
    /// Copied to the clipboard because the focused field is a password field.
    CopiedPasswordField,
    /// Kept on the clipboard because the Hyprland original-window paste guard
    /// blocked pasting (focus moved, target unverifiable, modifier held, or
    /// guard unavailable).
    CopiedWindowChanged,
}

impl Delivery {
    /// The delivery a clipboard method makes after `refusal` sent the text
    /// its way.
    pub(super) fn after_refusal(refusal: &OutputError) -> Option<Self> {
        match refusal {
            OutputError::NoTextField => Some(Delivery::CopiedNoTextField),
            OutputError::PasswordField(_) => Some(Delivery::CopiedPasswordField),
            _ => None,
        }
    }
}

/// Which output method delivered the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivered {
    /// The method's name, such as `wtype` or `clipboard`.
    pub driver: String,
    /// Whether an earlier method in the chain was skipped or failed first.
    pub fell_back: bool,
    /// The text the method was given: the caller's, after the changes this
    /// module makes for the keyboard tools.
    pub text: String,
    /// Whether the text was delivered normally or redirected to the clipboard
    /// by an input-method refusal (no text field / password field).
    pub delivery: Delivery,
}

impl Delivered {
    /// Whether the text went in at the cursor. Clipboard drivers only copy it
    /// for the user to paste, so no BackSpace can take it out again.
    pub fn at_cursor(&self) -> bool {
        !self.driver.starts_with("clipboard")
    }
}

/// [`output_with_fallback`], also saying which method delivered the text.
pub async fn deliver_with_fallback(
    chain: &[Box<dyn TextOutput>],
    text: &str,
    options: OutputOptions<'_>,
) -> Result<Delivered, OutputError> {
    output_with_fallback_report(chain, text, options).await.1
}

/// [`deliver_with_fallback`], also reporting which methods were skipped on
/// the way, so the caller can tell the user when the text landed on the
/// clipboard instead of being typed.
pub async fn output_with_fallback_report(
    chain: &[Box<dyn TextOutput>],
    text: &str,
    options: OutputOptions<'_>,
) -> (fallback::OutputReport, Result<Delivered, OutputError>) {
    // If the modifier guard is enabled, snapshot kernel-level key state and
    // wait for any held modifiers to be released. This prevents typed letters
    // from combining with Super/Ctrl/Alt/Shift and firing compositor or
    // application keybindings. Disabled and timed-out cases both leave the
    // chain runnable; only the latter skips keystroke-synthesizing methods.
    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut skip_keystroke_methods = false;
    // The evdev-based modifier_guard is Linux-only. macOS uses its own
    // wait_for_modifiers_release in osascript.rs and gets called separately
    // from the osascript output path.
    #[cfg(target_os = "linux")]
    if options.wait_for_modifier_release
        && chain_synthesizes_keystrokes(chain.iter().map(|o| o.name()))
        && !chain.iter().any(|output| output.name() == "uinput")
    {
        let mut guard = modifier_guard::take_or_scan();
        let waited = std::time::Instant::now();
        let released = guard
            .wait_for_release(options.modifier_release_timeout)
            .await;
        tracing::debug!(
            elapsed_ms = waited.elapsed().as_millis() as u64,
            "modifier_guard: waited for modifier release"
        );
        // Dropping the guard here would close every keyboard device inline,
        // 65-140 ms before the paste on a desktop with nine of them.
        modifier_guard::close_in_background(guard);
        if released.is_err() {
            tracing::warn!(
                timeout_ms = options.modifier_release_timeout.as_millis() as u64,
                "Modifier keys still held after timeout; skipping \
                 keystroke-synthesizing methods and using clipboard fallback \
                 to avoid triggering keybindings"
            );
            // Surface the fallback to the user so they know where the
            // transcription went. Silent clipboard fallback leaves users
            // staring at an empty cursor wondering why nothing was typed.
            crate::notification::send(
                "Voxtype",
                "Modifier key held too long, transcription copied to clipboard.",
            )
            .await;
            skip_keystroke_methods = true;
        }
    } else {
        // Output did not need modifier release (e.g. clipboard/file mode or
        // wait_for_modifier_release disabled); drop any prefetched scan.
        modifier_guard::discard_prefetched();
    }

    // Run pre-output hook if configured (e.g., switch to modifier-suppressing submap)
    if let Some(cmd) = options.pre_output_command {
        if let Err(e) = run_hook(cmd, "pre_output").await {
            tracing::warn!("{}", e);
            // Continue anyway - best effort
        }
    }

    let (report, result) =
        fallback::run_chain(chain, text, skip_keystroke_methods, options.history_context).await;

    // Run post-output hook if configured (e.g., reset submap)
    // Always run this, even on failure, to ensure cleanup
    if let Some(cmd) = options.post_output_command {
        let outcome = if result.is_ok() {
            PostOutputOutcome::Done
        } else {
            PostOutputOutcome::Error
        };
        if let Err(e) = run_post_output_hook(cmd, outcome).await {
            tracing::warn!("{}", e);
        }
    }

    (report, result)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #938: hyprland can't type text, so type mode drops it. #1308: an
    /// order that named only hyprland is not widened to the default chain.
    #[test]
    #[cfg(not(target_os = "macos"))]
    fn type_mode_skips_the_paste_only_hyprland_driver() {
        assert_eq!(
            type_mode_driver_order(Some(&[OutputDriver::Hyprland, OutputDriver::Ydotool])),
            Some(vec![OutputDriver::Ydotool])
        );
        assert_eq!(
            type_mode_driver_order(Some(&[OutputDriver::Hyprland])),
            Some(vec![])
        );
        assert_eq!(type_mode_driver_order(Some(&[])), Some(vec![]));
        assert_eq!(type_mode_driver_order(None), None);

        // An explicit paste-only order must not be widened to the default
        // typing drivers. The transcript is copied instead.
        let config = OutputConfig {
            driver_order: Some(vec![OutputDriver::Hyprland]),
            fallback_to_clipboard: false,
            ..Default::default()
        };
        let names = chain_names(&config);
        assert_eq!(names, vec!["clipboard (wl-copy)"]);
    }

    #[cfg(not(target_os = "macos"))]
    fn chain_names(config: &OutputConfig) -> Vec<&'static str> {
        create_output_chain(config)
            .iter()
            .map(|output| output.name())
            .collect()
    }

    /// #1308: `fallback_to_clipboard` copies. It must not synthesize Ctrl+V.
    #[test]
    #[cfg(not(target_os = "macos"))]
    fn type_mode_clipboard_fallback_copies_without_pasting() {
        let config = OutputConfig {
            mode: crate::config::OutputMode::Type,
            fallback_to_clipboard: true,
            driver_order: Some(vec![OutputDriver::Wtype, OutputDriver::Clipboard]),
            ..Default::default()
        };
        let names = chain_names(&config);
        assert!(
            !names.iter().any(|name| name.starts_with("paste")),
            "fallback_to_clipboard inserted PasteOutput: {names:?}"
        );
        assert_eq!(names, vec!["wtype", "clipboard (wl-copy)"]);
    }

    /// #1308: an explicit order that filters down to no typing driver stays
    /// narrowed. The default chain (eitype, dotool, ydotool) must not return.
    #[test]
    #[cfg(not(target_os = "macos"))]
    fn type_mode_explicit_empty_order_uses_clipboard_not_default_drivers() {
        for order in [vec![OutputDriver::Hyprland], vec![]] {
            let config = OutputConfig {
                mode: crate::config::OutputMode::Type,
                fallback_to_clipboard: true,
                driver_order: Some(order),
                ..Default::default()
            };
            let names = chain_names(&config);
            assert_eq!(names, vec!["clipboard (wl-copy)"]);
        }

        // A CLI override is an explicit order too, even when config has none.
        let overridden = create_output_chain_with_override(
            &OutputConfig {
                mode: crate::config::OutputMode::Type,
                fallback_to_clipboard: true,
                driver_order: None,
                ..Default::default()
            },
            Some(&[OutputDriver::Hyprland]),
        );
        let names: Vec<_> = overridden.iter().map(|output| output.name()).collect();
        assert_eq!(names, vec!["clipboard (wl-copy)"]);
    }

    /// An unset `driver_order` still uses the default typing chain, and the
    /// clipboard fallback still does not insert a paste.
    #[test]
    #[cfg(not(target_os = "macos"))]
    fn type_mode_unset_order_keeps_default_drivers() {
        let config = OutputConfig {
            mode: crate::config::OutputMode::Type,
            fallback_to_clipboard: true,
            driver_order: None,
            ..Default::default()
        };
        assert_eq!(
            chain_names(&config),
            vec![
                "wtype",
                "eitype",
                "dotool",
                "ydotool",
                "clipboard (wl-copy)",
                "clipboard (xclip/xsel)",
            ]
        );
    }

    #[tokio::test]
    async fn run_hook_returns_when_the_shell_exits() {
        // A hook that leaves a process in the background (e.g. `wl-copy`
        // restoring the clipboard) must not stall output until that process
        // exits: the background child inherits the hook's stderr pipe.
        let start = std::time::Instant::now();
        run_hook("sleep 5 &", "test").await.unwrap();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(2),
            "waited {:?} for a background child",
            start.elapsed()
        );
    }

    #[tokio::test]
    async fn run_hook_reports_stderr_of_a_failing_hook() {
        let err = run_hook("echo boom >&2; exit 3", "test").await.unwrap_err();
        assert!(err.contains("boom"), "{err}");
    }

    #[tokio::test]
    async fn run_post_output_hook_sets_voxtype_output_env() {
        for (outcome, expected) in [
            (PostOutputOutcome::Done, "done"),
            (PostOutputOutcome::Cancelled, "cancelled"),
            (PostOutputOutcome::Empty, "empty"),
            (PostOutputOutcome::Error, "error"),
        ] {
            let cmd = format!("[ \"$VOXTYPE_OUTPUT\" = \"{expected}\" ]");
            run_post_output_hook(&cmd, outcome)
                .await
                .unwrap_or_else(|e| panic!("VOXTYPE_OUTPUT mismatch for {expected}: {e}"));
        }
    }

    #[tokio::test]
    async fn output_with_fallback_report_passes_outcome_to_post_output_hook() {
        struct StubOutput {
            succeed: bool,
        }

        #[async_trait::async_trait]
        impl TextOutput for StubOutput {
            async fn output(&self, _text: &str) -> Result<(), OutputError> {
                if self.succeed {
                    Ok(())
                } else {
                    Err(OutputError::InjectionFailed("stub failure".into()))
                }
            }
            async fn is_available(&self) -> bool {
                true
            }
            fn name(&self) -> &'static str {
                "stub"
            }
        }

        let ok_chain: Vec<Box<dyn TextOutput>> = vec![Box::new(StubOutput { succeed: true })];
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("outcome");
        let hook = format!("printf '%s' \"$VOXTYPE_OUTPUT\" > {}", marker.display());

        let (_, res) = output_with_fallback_report(
            &ok_chain,
            "hello",
            OutputOptions {
                history_context: None,
                pre_output_command: None,
                post_output_command: Some(&hook),
                wait_for_modifier_release: false,
                modifier_release_timeout: std::time::Duration::ZERO,
            },
        )
        .await;
        assert!(res.is_ok());
        assert_eq!(std::fs::read_to_string(&marker).unwrap(), "done");

        let err_chain: Vec<Box<dyn TextOutput>> = vec![Box::new(StubOutput { succeed: false })];
        let (_, res) = output_with_fallback_report(
            &err_chain,
            "hello",
            OutputOptions {
                history_context: None,
                pre_output_command: None,
                post_output_command: Some(&hook),
                wait_for_modifier_release: false,
                modifier_release_timeout: std::time::Duration::ZERO,
            },
        )
        .await;
        assert!(res.is_err());
        assert_eq!(std::fs::read_to_string(&marker).unwrap(), "error");
    }

    #[test]
    fn file_mode_warns_only_without_a_path() {
        let mut config = OutputConfig {
            mode: crate::config::OutputMode::File,
            ..Default::default()
        };
        assert!(file_mode_lacks_path(&config));

        config.file_path = Some(PathBuf::from("/tmp/notes.txt"));
        assert!(!file_mode_lacks_path(&config));

        config.file_path = None;
        config.mode = crate::config::OutputMode::Clipboard;
        assert!(!file_mode_lacks_path(&config));
    }

    #[test]
    fn test_normalize_quotes_no_change() {
        let text = "Hello, world! It's a test.";
        let result = normalize_quotes(text);
        assert!(matches!(result, Cow::Borrowed(_)));
        assert_eq!(result, text);
    }

    #[test]
    fn test_normalize_quotes_curly_apostrophe() {
        let text = "It\u{2019}s a test";
        let result = normalize_quotes(text);
        assert!(matches!(result, Cow::Owned(_)));
        assert_eq!(result, "It's a test");
    }

    #[test]
    fn test_normalize_quotes_all_single() {
        let text = "\u{2018}hello\u{2019} \u{201B}world\u{2032}";
        let result = normalize_quotes(text);
        assert_eq!(result, "'hello' 'world'");
    }

    #[test]
    fn test_normalize_quotes_all_double() {
        let text = "\u{201C}hello\u{201D} \u{201F}world\u{2033}";
        let result = normalize_quotes(text);
        assert_eq!(result, "\"hello\" \"world\"");
    }

    #[test]
    fn test_normalize_quotes_mixed() {
        let text = "\u{201C}Don\u{2019}t worry,\u{201D} she said.";
        let result = normalize_quotes(text);
        assert_eq!(result, "\"Don't worry,\" she said.");
    }

    #[test]
    fn test_normalize_quotes_empty() {
        let text = "";
        let result = normalize_quotes(text);
        assert!(matches!(result, Cow::Borrowed(_)));
        assert_eq!(result, "");
    }

    #[test]
    fn test_normalize_quotes_unicode_preserved() {
        let text = "Café \u{2019} emoji 😀";
        let result = normalize_quotes(text);
        assert_eq!(result, "Café ' emoji 😀");
    }

    /// New drivers are opt-in: an upgrade must never change which driver
    /// types a user's text.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn opt_in_drivers_are_never_in_the_default_chain() {
        assert!(!DEFAULT_DRIVER_ORDER.contains(&OutputDriver::Xdotool));
        assert!(!DEFAULT_DRIVER_ORDER.contains(&OutputDriver::Kwtype));
        assert!(!DEFAULT_DRIVER_ORDER.contains(&OutputDriver::KwinType));
        assert!(!DEFAULT_DRIVER_ORDER.contains(&OutputDriver::Fcitx5));
        assert!(!DEFAULT_DRIVER_ORDER.contains(&OutputDriver::WlImeType));
        assert_eq!(
            DEFAULT_DRIVER_ORDER,
            &[
                OutputDriver::Wtype,
                OutputDriver::Eitype,
                OutputDriver::Dotool,
                OutputDriver::Ydotool,
                OutputDriver::Clipboard,
                OutputDriver::Xclip,
            ]
        );
    }

    #[test]
    fn test_is_keystroke_method_classification() {
        assert!(is_keystroke_method("wtype"));
        assert!(is_keystroke_method("eitype"));
        assert!(is_keystroke_method("dotool"));
        assert!(is_keystroke_method("ydotool"));
        assert!(is_keystroke_method("xdotool"));
        assert!(is_keystroke_method("kwtype"));
        assert!(is_keystroke_method("kwin-type"));
        assert!(is_keystroke_method("cgevent (macOS native)"));
        assert!(is_keystroke_method("osascript (macOS)"));
        assert!(is_keystroke_method("paste (clipboard + keystroke)"));
        assert!(is_keystroke_method("paste (pbcopy + Cmd+V)"));
        assert!(!is_keystroke_method("clipboard (wl-copy)"));
        assert!(!is_keystroke_method("clipboard (xclip/xsel)"));
        assert!(!is_keystroke_method("clipboard (pbcopy)"));
        assert!(!is_keystroke_method("fcitx5"));
        assert!(!is_keystroke_method("wl-ime-type"));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn test_chain_synthesizes_keystrokes() {
        assert!(!chain_synthesizes_keystrokes(["clipboard (wl-copy)"]));
        assert!(!chain_synthesizes_keystrokes([
            "clipboard (wl-copy)",
            "clipboard (xclip/xsel)"
        ]));
        assert!(!chain_synthesizes_keystrokes(std::iter::empty::<&str>()));
        assert!(chain_synthesizes_keystrokes([
            "paste (clipboard + keystroke)"
        ]));
        assert!(chain_synthesizes_keystrokes([
            "wtype",
            "dotool",
            "clipboard (wl-copy)"
        ]));
    }

    #[test]
    fn test_find_ydotool_socket_returns_none_when_no_socket() {
        // In a test environment there should be no ydotoold running, so this
        // should return None (no socket file exists at any candidate path).
        // This primarily verifies the function does not panic.
        let _result = find_ydotool_socket();
    }

    #[test]
    fn test_find_ydotool_socket_respects_env_override() {
        use std::os::unix::net::UnixListener;

        let dir = tempfile::tempdir().unwrap();
        let sock_path = dir.path().join(".ydotool_socket");

        // Create a real Unix socket so metadata().file_type().is_socket() is true
        let _listener = UnixListener::bind(&sock_path).unwrap();

        // Temporarily set YDOTOOL_SOCKET to point at our test socket.
        // This is inherently racy in multi-threaded test runs, but it's the
        // simplest way to exercise the env-var priority path.
        std::env::set_var("YDOTOOL_SOCKET", &sock_path);
        let result = find_ydotool_socket();
        std::env::remove_var("YDOTOOL_SOCKET");

        assert_eq!(result, Some(sock_path));
    }

    #[test]
    fn test_find_ydotool_socket_rejects_symlink_override() {
        use std::os::unix::net::UnixListener;

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("real.sock");
        let link = dir.path().join("linked.sock");
        let _listener = UnixListener::bind(&target).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();

        std::env::set_var("YDOTOOL_SOCKET", &link);
        let result = find_ydotool_socket();
        std::env::remove_var("YDOTOOL_SOCKET");

        assert_ne!(result, Some(link));
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn test_paste_chain_includes_clipboard_fallback_when_enabled() {
        let config = OutputConfig {
            mode: crate::config::OutputMode::Paste,
            fallback_to_clipboard: true,
            ..Default::default()
        };
        let names: Vec<&str> = create_output_chain(&config)
            .iter()
            .map(|o| o.name())
            .collect();
        assert_eq!(
            names,
            vec![
                "paste (clipboard + keystroke)",
                "clipboard (wl-copy)",
                "clipboard (xclip/xsel)",
            ]
        );
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn test_paste_chain_no_clipboard_fallback_when_disabled() {
        let config = OutputConfig {
            mode: crate::config::OutputMode::Paste,
            fallback_to_clipboard: false,
            ..Default::default()
        };
        let names: Vec<&str> = create_output_chain(&config)
            .iter()
            .map(|o| o.name())
            .collect();
        assert_eq!(names, vec!["paste (clipboard + keystroke)"]);
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn test_paste_chain_keeps_clipboard_fallback_when_hyprland_guard_enabled() {
        let config = OutputConfig {
            mode: crate::config::OutputMode::Paste,
            fallback_to_clipboard: false,
            hyprland_require_original_window: true,
            ..Default::default()
        };
        let start_window = focus::PinnedWindow::Hyprland {
            address: "0x55ddf20557b0".to_string(),
            center: None,
            title: Some("foot".to_string()),
        };
        let names: Vec<&str> = create_output_chain_for_window(&config, Some(&start_window))
            .iter()
            .map(|o| o.name())
            .collect();
        assert_eq!(
            names,
            vec![
                "paste (clipboard + keystroke)",
                "clipboard (wl-copy)",
                "clipboard (xclip/xsel)",
            ]
        );
    }

    #[test]
    fn hook_notice_names_the_hook_and_its_setting() {
        let n = hook_failure_notice(
            "post_output",
            &hook_failure_reason(Some(1), "hyprctl: no such submap\nmore"),
        );
        assert_eq!(n.title, "Voxtype: post_output hook failed");
        assert!(n
            .body
            .starts_with("The post_output command exited with code 1: hyprctl: no such submap."));
        assert!(n.body.contains("`post_output_command` in [output]"));
        let n = hook_failure_notice("external_trigger_stop", &hook_failure_reason(None, ""));
        assert!(n.body.contains("was killed by a signal."));
        assert!(n.body.contains("[audio]"));
    }

    #[test]
    fn test_sanitize_urgency_valid() {
        assert_eq!(sanitize_urgency("low"), "low");
        assert_eq!(sanitize_urgency("normal"), "normal");
        assert_eq!(sanitize_urgency("critical"), "critical");
    }

    #[test]
    fn test_sanitize_urgency_invalid_falls_back_to_normal() {
        assert_eq!(sanitize_urgency(""), "normal");
        assert_eq!(sanitize_urgency("LOW"), "normal");
        assert_eq!(sanitize_urgency("urgent"), "normal");
        assert_eq!(sanitize_urgency("--rm -rf /"), "normal");
    }

    #[test]
    fn test_apply_append_text() {
        assert_eq!(apply_append_text("One.", None).as_ref(), "One.");
        assert_eq!(apply_append_text("One.", Some("")).as_ref(), "One.");
        assert_eq!(apply_append_text("One.", Some(" ")).as_ref(), "One. ");
        assert_eq!(apply_append_text("One.", Some("\n")).as_ref(), "One.\n");
    }

    #[test]
    fn fcitx5_and_wl_ime_type_turn_streaming_off() {
        let mut config = OutputConfig::default();
        assert!(supports_streaming(&config));
        config.driver_order = Some(vec![OutputDriver::Wtype, OutputDriver::Clipboard]);
        assert!(supports_streaming(&config));
        config.driver_order = Some(vec![OutputDriver::Fcitx5, OutputDriver::Clipboard]);
        assert!(!supports_streaming(&config));
        config.driver_order = Some(vec![OutputDriver::WlImeType, OutputDriver::Clipboard]);
        assert!(!supports_streaming(&config));
        config.mode = crate::config::OutputMode::Clipboard;
        assert!(supports_streaming(&config));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn wl_ime_type_driver_order_skips_implicit_paste_fallback() {
        let config = OutputConfig {
            mode: crate::config::OutputMode::Type,
            driver_order: Some(vec![OutputDriver::WlImeType, OutputDriver::Clipboard]),
            fallback_to_clipboard: true,
            ..Default::default()
        };
        let names: Vec<&str> = create_output_chain(&config)
            .iter()
            .map(|o| o.name())
            .collect();
        assert_eq!(names, vec!["wl-ime-type", "clipboard (wl-copy)"]);
    }

    #[tokio::test]
    async fn fcitx5_refusal_falls_through_to_distinct_clipboard_delivery() {
        struct Fake {
            name: &'static str,
            result: fn() -> Result<(), OutputError>,
        }
        #[async_trait::async_trait]
        impl TextOutput for Fake {
            async fn output(&self, _text: &str) -> Result<(), OutputError> {
                (self.result)()
            }
            async fn is_available(&self) -> bool {
                true
            }
            fn name(&self) -> &'static str {
                self.name
            }
        }
        let no_hooks = || OutputOptions {
            history_context: None,
            pre_output_command: None,
            post_output_command: None,
            wait_for_modifier_release: false,
            modifier_release_timeout: std::time::Duration::ZERO,
        };

        let chain: Vec<Box<dyn TextOutput>> = vec![
            Box::new(Fake {
                name: "fcitx5",
                result: || Err(OutputError::NoTextField),
            }),
            Box::new(Fake {
                name: "clipboard (wl-copy)",
                result: || Ok(()),
            }),
        ];
        let delivered = output_with_fallback_report(&chain, "hello", no_hooks())
            .await
            .1
            .unwrap();
        assert_eq!(delivered.delivery, Delivery::CopiedNoTextField);

        let chain: Vec<Box<dyn TextOutput>> = vec![
            Box::new(Fake {
                name: "fcitx5",
                result: || Err(OutputError::PasswordField("keepassxc".into())),
            }),
            Box::new(Fake {
                name: "clipboard (xclip/xsel)",
                result: || Ok(()),
            }),
        ];
        let delivered = output_with_fallback_report(&chain, "hello", no_hooks())
            .await
            .1
            .unwrap();
        assert_eq!(delivered.delivery, Delivery::CopiedPasswordField);

        let chain: Vec<Box<dyn TextOutput>> = vec![
            Box::new(Fake {
                name: "fcitx5",
                result: || Err(OutputError::NoTextField),
            }),
            Box::new(Fake {
                name: "wtype",
                result: || Ok(()),
            }),
        ];
        let delivered = output_with_fallback_report(&chain, "hello", no_hooks())
            .await
            .1
            .unwrap();
        assert_eq!(delivered.delivery, Delivery::Delivered);

        let chain: Vec<Box<dyn TextOutput>> = vec![
            Box::new(Fake {
                name: "wl-ime-type",
                result: || Err(OutputError::NoTextField),
            }),
            Box::new(Fake {
                name: "clipboard (wl-copy)",
                result: || Ok(()),
            }),
        ];
        let delivered = output_with_fallback_report(&chain, "hello", no_hooks())
            .await
            .1
            .unwrap();
        assert_eq!(delivered.delivery, Delivery::CopiedNoTextField);
    }
}
