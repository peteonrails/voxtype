//! Error types for voxtype
//!
//! Uses thiserror for ergonomic error definitions with clear messages
//! that guide users toward fixing common issues.

use thiserror::Error;

/// Top-level error type for the voxtype application
#[derive(Error, Debug)]
pub enum VoxtypeError {
    #[error("Configuration error: {0}")]
    Config(String),

    #[error("Hotkey error: {0}")]
    Hotkey(#[from] HotkeyError),

    #[error("Audio capture error: {0}")]
    Audio(#[from] AudioError),

    #[error("Transcription error: {0}")]
    Transcribe(#[from] TranscribeError),

    #[error("Output error: {0}")]
    Output(#[from] OutputError),

    #[error("Meeting error: {0}")]
    Meeting(#[from] MeetingError),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
}

/// Errors related to hotkey detection
#[derive(Error, Debug)]
pub enum HotkeyError {
    #[error("Cannot open input device '{0}': the built-in hotkey needs to read the keyboard directly.\n  Recommended: bind 'voxtype record start'/'record stop' (or 'record toggle') in your compositor and set [hotkey] enabled = false.\n  Joining the 'input' group also works, but lets every program you run read every keystroke. See docs/USER_MANUAL.md, \"The input group trade-off\".")]
    DeviceAccess(String),

    #[error("Cannot open input device '{0}': you are in the 'input' group, but this session started before you were added.\n  Recommended: bind 'voxtype record start'/'record stop' (or 'record toggle') in your compositor and set [hotkey] enabled = false, which needs no group.\n  To keep the built-in hotkey, log out completely and back in (or reboot), then restart voxtype.")]
    InputGroupInactive(String),

    #[error("Permission denied opening input device '{0}', although this process is in the 'input' group.\n  Recommended: bind 'voxtype record start'/'record stop' (or 'record toggle') in your compositor and set [hotkey] enabled = false.\n  To keep the built-in hotkey, check the device permissions with: ls -l /dev/input/event*")]
    DeviceDenied(String),

    #[error("Unknown key name: '{0}'. Use evtest or wev to find valid key names.")]
    UnknownKey(String),

    #[error("No keyboard device found in /dev/input/. Plug in a keyboard and restart voxtype, or bind 'voxtype record toggle' in your compositor and set [hotkey] enabled = false.")]
    NoKeyboard,

    #[error("evdev error: {0}")]
    Evdev(String),
}

/// Errors related to audio capture
#[derive(Error, Debug)]
pub enum AudioError {
    #[error("Audio connection failed: {0}")]
    Connection(String),

    #[error("Audio device not found: '{0}'. List devices with: pactl list sources short")]
    DeviceNotFound(String),

    #[error("Audio device not found: '{requested}'.\n{available}")]
    DeviceNotFoundWithList {
        requested: String,
        available: String,
    },

    #[error("Recording timeout: exceeded {0} seconds")]
    Timeout(u32),

    #[error("No audio was captured. Check your microphone.")]
    EmptyRecording,

    #[error("Audio stream error: {0}")]
    StreamError(String),

    #[error(
        "No sound server answered within {0} s. Is PipeWire or PulseAudio running?\n  \
         Check: systemctl --user status pipewire pipewire-pulse"
    )]
    NoSoundServer(u64),
}

/// Errors related to speech-to-text transcription
#[derive(Error, Debug)]
pub enum TranscribeError {
    #[error("Model not found: {0}\n  Run 'voxtype setup' to download models.")]
    ModelNotFound(String),

    #[error("Transcriber initialization failed: {0}")]
    InitFailed(String),

    #[error("{0}\n  [whisper] gpu_required is set, so Voxtype will not transcribe on the CPU. Check that the GPU driver works with vulkaninfo --summary or nvidia-smi.")]
    GpuUnavailable(String),

    #[error("Transcription failed: {0}")]
    InferenceFailed(String),

    #[error("Audio format error: {0}")]
    AudioFormat(String),

    #[error("Configuration error: {0}")]
    ConfigError(String),

    #[error("Network error: {0}")]
    NetworkError(String),

    #[error("Remote server error: {0}")]
    RemoteError(String),

    #[error("{0}")]
    LicenseRequired(String),
}

/// Errors related to Voice Activity Detection
#[derive(Error, Debug)]
pub enum VadError {
    #[error("VAD model not found: {0}\n  Run 'voxtype setup vad' to download.")]
    ModelNotFound(String),

    #[error("VAD initialization failed: {0}")]
    InitFailed(String),

    #[error("VAD detection failed: {0}")]
    DetectionFailed(String),
}

/// Errors related to text output
#[derive(Error, Debug)]
pub enum OutputError {
    #[error(
        "Keyboard output stopped: {0}. No fallback was attempted; native output did not access the clipboard."
    )]
    KeyboardStopped(String),
    #[error("ydotool daemon not running.\n  Start with: systemctl --user start ydotool\n  Enable at boot: systemctl --user enable ydotool")]
    YdotoolNotRunning,

    #[error("ydotool not found in PATH. Install via your package manager.")]
    YdotoolNotFound,

    #[error("dotool not found in PATH. Install from https://sr.ht/~geb/dotool/")]
    DotoolNotFound,

    #[error("xdotool not found in PATH. Install via your package manager (e.g. sudo pacman -S xdotool).")]
    XdotoolNotFound,

    #[error("kwtype not found in PATH. Install it from https://github.com/Sporif/KWtype (Arch: kwtype-git from the AUR)")]
    KwtypeNotFound,

    #[error("kwin-type not found in PATH. Install it from https://git.zx2c4.com/kwin-type/")]
    KwinTypeNotFound,

    #[error("wl-ime-type not found in PATH. Install it from https://gitlab.freedesktop.org/emersion/wl-ime-type (Arch: wl-ime-type-git from the AUR)")]
    WlImeTypeNotFound,

    #[error("wtype not found in PATH. Install via your package manager.")]
    WtypeNotFound,

    #[error("eitype not found in PATH. Install via: cargo install eitype")]
    EitypeNotFound,

    #[error("wl-copy not found in PATH. Install wl-clipboard via your package manager.")]
    WlCopyNotFound,

    #[error("wl-paste not found in PATH. Install wl-clipboard via your package manager.")]
    WlPasteNotFound,

    #[error("xclip not found in PATH. Install xclip via your package manager.")]
    XclipNotFound,

    #[error(
        "Neither xclip nor xsel is available for X11 clipboard access.\n  \
         Install one via your package manager:\n    \
         sudo pacman -S xclip   # Arch / Manjaro\n    \
         sudo apt install xclip # Debian / Ubuntu\n    \
         sudo dnf install xclip # Fedora"
    )]
    X11ClipboardToolMissing,

    #[error("Text injection failed: {0}")]
    InjectionFailed(String),

    #[cfg(feature = "portal")]
    #[error("Portal typing failed: {0}")]
    PortalFailed(String),

    #[error("Ctrl+V simulation failed: {0}")]
    CtrlVFailed(String),

    /// The input method reported that no text field has focus, so there is
    /// nowhere to type. The chain falls through (normally to the clipboard)
    /// and the session reports that distinct outcome.
    #[error("No text field has focus")]
    NoTextField,

    /// The focused field is a password or other sensitive field, which
    /// dictation never types into.
    #[error("The focused field in {0} is a password field")]
    PasswordField(String),

    /// The Hyprland original-window paste guard blocked pasting (focus moved,
    /// target window could not be verified, physical modifiers were held, or
    /// the Hyprland guard was unavailable), leaving the transcript on the
    /// clipboard without synthesizing a paste keystroke.
    #[error("Paste blocked by Hyprland original-window guard: {0}")]
    PasteGuarded(String),

    #[error(
        "All output methods failed. Ensure wtype, dotool, ydotool, wl-copy, or xclip is available."
    )]
    AllMethodsFailed,
}

/// Errors related to meeting transcription
#[derive(Error, Debug)]
pub enum MeetingError {
    #[error("Meeting already in progress")]
    AlreadyInProgress,

    #[error("No meeting in progress")]
    NotInProgress,

    #[error("No active meeting to pause")]
    NotActive,

    #[error("No paused meeting to resume")]
    NotPaused,

    #[error("Transcriber not initialized")]
    TranscriberNotInitialized,

    #[error("Meeting storage error: {0}")]
    Storage(String),
}

/// Result type alias using VoxtypeError
pub type Result<T> = std::result::Result<T, VoxtypeError>;
