//! CLI definitions for zero-daemon one-shot dictation (`voxtype dictate`).
//!
//! Kept standalone (clap + std only) because `build.rs` and `xtask` include
//! `src/cli/` directly for man-page and completion generation.

use clap::{Args, Subcommand, ValueEnum};
use std::path::PathBuf;

/// Output mode override accepted by `voxtype dictate start|toggle --output-mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum DictateOutputMode {
    /// Simulate keyboard typing via the configured driver fallback chain
    Type,
    /// Copy transcription to the clipboard
    Clipboard,
    /// Copy transcription to the clipboard and paste with Ctrl+V
    Paste,
    /// Write transcription to a file (configured [output] file_path or --file)
    File,
}

/// Options shared by `voxtype dictate start` and `voxtype dictate toggle`.
#[derive(Debug, Clone, Args)]
pub struct DictateStartArgs {
    /// Print the finished transcript to stdout instead of typing or pasting.
    ///
    /// Runs in the foreground so stdout remains connected to your terminal or
    /// pipe until `voxtype dictate stop` (or Ctrl+C) ends the recording.
    #[arg(long, conflicts_with_all = ["exec", "output_mode", "file"])]
    pub stdout: bool,

    /// Execute a command with the finished transcript appended as its last argument.
    ///
    /// Example: `voxtype dictate start --exec notify-send Dictation`
    #[arg(
        long,
        value_name = "CMD",
        num_args = 1..,
        trailing_var_arg = true,
        allow_hyphen_values = true,
        conflicts_with_all = ["stdout", "output_mode", "file"]
    )]
    pub exec: Vec<String>,

    /// Override [output] mode for this dictation (type, clipboard, paste, file)
    #[arg(long, value_enum, value_name = "MODE")]
    pub output_mode: Option<DictateOutputMode>,

    /// Write transcription to this file (implies --output-mode file)
    #[arg(long, value_name = "PATH", conflicts_with_all = ["stdout", "exec"])]
    pub file: Option<PathBuf>,

    /// Override transcription model for this dictation
    #[arg(long, value_name = "MODEL")]
    pub model: Option<String>,

    /// Override transcription language for this dictation (e.g. en, de, auto)
    #[arg(long, value_name = "LANG")]
    pub language: Option<String>,

    /// Use a named profile from config.toml (engine, model, vocabulary, post-processing)
    #[arg(long, value_name = "NAME")]
    pub profile: Option<String>,

    /// Stay in the foreground instead of detaching a background recorder process
    #[arg(long)]
    pub foreground: bool,

    /// Disable VAD silence filtering for this dictation
    #[arg(long)]
    pub no_vad: bool,

    /// Suppress audio feedback cues for this dictation
    #[arg(long)]
    pub no_feedback: bool,
}

#[derive(Debug, Clone, Subcommand)]
pub enum DictateAction {
    /// Start a zero-daemon recording (loads model while you speak, exits after delivery)
    Start(DictateStartArgs),

    /// Stop the active zero-daemon recording, transcribe, deliver text, and exit
    Stop,

    /// Toggle zero-daemon dictation (stop if recording, start otherwise)
    Toggle(DictateStartArgs),

    /// Cancel the active zero-daemon recording without transcribing or delivering text
    Cancel,

    /// Print zero-daemon dictation status ("recording" or "idle")
    Status {
        /// Print status as JSON: {"state":"recording"|"idle"}
        #[arg(long)]
        json: bool,
    },
}

pub const DICTATE_AFTER_HELP: &str = "\
EXAMPLES:
  voxtype dictate start                      Start recording (exits to 0 MB RAM after stop)
  voxtype dictate stop                       Stop recording, transcribe, and type/paste
  voxtype dictate toggle                     Compositor keybinding: toggle start/stop
  voxtype dictate cancel                     Abort recording and discard audio
  voxtype dictate status                     Print 'recording' or 'idle'
  voxtype dictate start --stdout             Record in foreground, print transcript on stop
  voxtype dictate start --output-mode paste  Deliver via clipboard + Ctrl+V
  voxtype dictate toggle --exec wtype -- -s 10   Pass finished text as final argument to wtype
  voxtype --model base.en dictate toggle     Override model using top-level flags";
