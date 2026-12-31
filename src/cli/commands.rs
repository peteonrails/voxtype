//! Top-level subcommand enum.

use clap::builder::PossibleValuesParser;
use clap::{Subcommand, ValueEnum};

use super::{
    AdviseAction, CloudAction, ConfigAction, DictateAction, HistoryAction, InfoAction,
    MeetingAction, OsdAction, RecordAction, SetupAction,
};

/// Output format accepted by `voxtype transcribe --format`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum TranscribeFormat {
    /// Human-readable plain text output (default)
    #[default]
    Text,
    /// JSON array of timed segments: `[{"start": 0.0, "end": 4.2, "text": "..."}]`
    Json,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Run as daemon (default if no command specified)
    Daemon,

    /// Run menu bar helper (macOS)
    #[cfg(target_os = "macos")]
    Menubar,

    /// Launch daemon + menubar (used by Voxtype.app bundle)
    #[cfg(target_os = "macos")]
    #[command(hide = true)]
    AppLaunch,

    /// Transcribe an audio file or stdin (`-`)
    ///
    /// Reads a WAV file (or WAV stream on `-`) by default, or raw 16 kHz mono
    /// signed 16-bit little-endian PCM when `--raw` is passed. When reading
    /// from stdin, the transcription model loads in parallel with incoming audio.
    #[command(after_help = "\
EXAMPLES:
  voxtype transcribe recording.wav
  voxtype transcribe --plain recording.wav
  voxtype transcribe --format json recording.wav
  voxtype transcribe --result-json /tmp/result.json recording.wav
  pw-record --raw --rate=16000 --channels=1 --format=s16 - | voxtype transcribe --raw --plain -
  voxtype transcribe --raw --output recording.pcm")]
    Transcribe {
        /// Path to audio file, or `-` to read from stdin
        file: std::path::PathBuf,

        /// Override transcription engine
        #[arg(
            long,
            value_name = "ENGINE",
            long_help = format!("Override transcription engine: {}", super::engine_names_csv()),
        )]
        engine: Option<String>,

        /// Treat input as raw 16 kHz mono s16le PCM instead of WAV
        #[arg(long)]
        raw: bool,

        /// Print only the processed transcript to stdout (diagnostics go to stderr)
        #[arg(long)]
        plain: bool,

        /// Deliver the finished transcript through the configured [output] driver instead of stdout
        #[arg(long)]
        output: bool,

        /// Output format: `text` (default) or `json` (array of `{start, end, text}` segments in seconds; diagnostics go to stderr)
        #[arg(
            long,
            value_enum,
            value_name = "FORMAT",
            default_value_t = TranscribeFormat::Text,
        )]
        format: TranscribeFormat,

        /// Write a versioned JSON result object to PATH (mode 0600, atomic, refuses to overwrite)
        ///
        /// Writes `{schema_version, status, engine, raw_text, text, segments}`
        /// to PATH, keeps transcript text off stdout (even when combined with
        /// `--format json`), and sends diagnostics to stderr. Refuses to
        /// overwrite an existing path and leaves no file on error.
        #[arg(long, value_name = "PATH")]
        result_json: Option<std::path::PathBuf>,
    },

    /// Zero-daemon one-shot dictation (0 MB idle RAM)
    ///
    /// Records immediately on `start` or `toggle` while loading VoxASR and
    /// TextProcessor on a background thread. On `stop`, finishes transcription,
    /// runs VAD and text cleanup, delivers via your configured output driver
    /// (or `--stdout` / `--exec`), and exits to 0 MB resident memory.
    ///
    /// Uses crash-safe flock() locking (`dictate.lock`) and turn-ordering
    /// (`dictate.turn`) so a new recording can start while the previous one is
    /// still transcribing, with text still landing in spoken order.
    #[command(after_help = super::DICTATE_AFTER_HELP)]
    Dictate {
        #[command(subcommand)]
        action: DictateAction,
    },

    /// Internal: Worker process for GPU-isolated transcription
    /// Reads audio from stdin, writes transcription result to stdout
    #[command(hide = true)]
    TranscribeWorker {
        /// Model name or path (passed from parent process)
        #[arg(long)]
        model: Option<String>,

        /// Language code (passed from parent process)
        #[arg(long)]
        language: Option<String>,

        /// Per-language detection weights (passed from parent process)
        #[arg(long, hide = true)]
        language_weights: Option<String>,

        /// Enable translation to English (passed from parent process)
        #[arg(long)]
        translate: bool,

        /// Number of threads for inference (passed from parent process)
        #[arg(long)]
        threads: Option<usize>,

        /// Initial prompt merged with the recording's vocabulary by the parent
        #[arg(long, hide = true)]
        initial_prompt: Option<String>,
    },

    /// Setup and installation utilities
    Setup {
        #[command(subcommand)]
        action: Option<SetupAction>,

        /// Download model if missing (shorthand for basic setup)
        #[arg(long)]
        download: bool,

        /// Specify which model to download (use with --download).
        /// Whisper: tiny, base, small, medium, large-v3, large-v3-turbo (and .en variants).
        /// Parakeet/Cohere/GGUF: .gguf filenames shown by `voxtype info models`.
        /// TinyASR: .tzf pack filenames (e.g. en-ru-uk.tzf, fr-de.tzf) shown by `voxtype info models`.
        #[arg(long, value_name = "NAME")]
        model: Option<String>,

        /// Suppress all output (for scripting/automation)
        #[arg(long)]
        quiet: bool,

        /// Suppress only "Next steps" instructions
        #[arg(long)]
        no_post_install: bool,

        /// Also switch the config to use the model, the way the interactive
        /// picker does: sets `engine` and `<engine>.model`.
        ///
        /// Off by default. Downloading a model does not select it, so a GUI's
        /// Download button and scripted pre-downloads can't change which
        /// engine the daemon loads. Select a model explicitly with
        /// `voxtype config set <engine>.model <NAME>`.
        #[arg(long)]
        activate: bool,

        /// How download progress is reported: human (curl's progress bar) or
        /// json (one NDJSON event per update on stdout, for a GUI to render).
        ///
        /// json implies --quiet for human status lines; stdout carries only
        /// events. Failures still exit non-zero, with an "error" event
        /// alongside.
        #[arg(
            long,
            value_name = "FORMAT",
            default_value = "human",
            value_parser = PossibleValuesParser::new(super::PROGRESS_FORMATS),
            env = "VOXTYPE_PROGRESS_FORMAT",
        )]
        progress_format: String,
    },

    /// Check that everything voxtype needs is installed and working
    ///
    /// Runs one health check over the whole setup and prints each result with
    /// its fix: ✓ is fine, ! works but is degraded, ✗ is broken. Checks follow
    /// your config, so features you have not enabled are not checked.
    ///
    /// Covered: CPU compatibility, config and models directories, the config
    /// file, leftover 1.x multi-binary/shim/systemd artifacts, legacy 1.x ONNX
    /// or deprecated-quantization models, GPU runtime libraries (Vulkan), the
    /// configured engine's model (and the Whisper secondary model), the VAD
    /// model when VAD is on, the audio input device, WAYLAND_DISPLAY/DISPLAY
    /// in the systemd user environment, the text output method (including KDE
    /// Wayland kwin-type readiness), /dev/input access for the built-in hotkey,
    /// desktop notifications, the OSD frontend (and Quickshell's `qs`) when the
    /// OSD is on, pactl/parec when meeting mode is on, the systemd user
    /// service (and drop-ins), and the voxtype-setup skill for coding agents
    /// it finds.
    ///
    /// Nothing is downloaded and nothing is changed. The daemon runs the
    /// quick subset of these checks at startup and sends one notification
    /// listing any errors.
    ///
    /// Exit status: 0 when no check failed (warnings allowed), 1 when at
    /// least one did. `voxtype setup check` prints the same report and always
    /// exits 0, as it always has.
    #[command(after_help = "\
EXAMPLES:
  voxtype doctor                     Check everything, with fixes
  voxtype doctor --json              Machine-readable results
  voxtype doctor --json | jq '.checks[] | select(.severity != \"ok\")'
  voxtype -c ~/alt.toml doctor       Check against another config file")]
    Doctor {
        /// Print results as JSON: {ok, errors, warnings, checks: [{id,
        /// severity, message, fix}]}. Severity is "ok", "warn" or "error";
        /// ids such as "transcription.model" are stable for scripts.
        #[arg(long)]
        json: bool,
    },

    /// Inspect effective settings and suggest configuration improvements
    ///
    /// Checks your effective settings (with provenance from config file,
    /// environment, CLI flags, or defaults), detected hardware/session, and
    /// verified runtime acceleration, then recommends concrete improvements
    /// for output drivers, models, acceleration, and model residency.
    ///
    /// Opening or running `voxtype advise` never modifies config.toml,
    /// downloads models, or records audio.
    #[command(after_help = "\
EXAMPLES:
  voxtype advise                             Inspect configuration and show suggestions
  voxtype advise --json                      Machine-readable advisor report
  voxtype advise review <ID>                 Preview exact config diff before applying
  voxtype advise apply <ID>                  Apply a suggestion (preserves comments)
  voxtype advise dismiss <ID>                Dismiss until evidence changes
  voxtype advise dismiss <ID> --snooze-days 7  Snooze for 7 days
  voxtype advise undo                        Restore previous config from last apply
  voxtype advise benchmark --consent         Run local synthetic-audio benchmark")]
    Advise {
        #[command(subcommand)]
        action: Option<AdviseAction>,

        /// Machine-readable JSON output (accepted by every subcommand)
        #[arg(long, global = true)]
        json: bool,

        /// Include dismissed and snoozed suggestions in the report
        #[arg(long)]
        show_dismissed: bool,
    },

    /// Show or modify configuration
    ///
    /// With no subcommand, prints the resolved configuration. Use `voxtype
    /// config set engine <NAME>` to change the active transcription engine
    /// in the on-disk config file (preserving comments and other settings).
    Config {
        #[command(subcommand)]
        action: Option<ConfigAction>,
    },

    /// Inspect runtime/install information
    Info {
        #[command(subcommand)]
        action: InfoAction,
    },

    /// Save, remove or check cloud engines' API keys
    Keys {
        #[command(subcommand)]
        action: super::KeysAction,
    },

    /// On-screen display utilities
    Osd {
        #[command(subcommand)]
        action: OsdAction,
    },

    /// Open the interactive configuration TUI
    Configure {
        /// Render as if installed from a package (for testing source builds).
        #[arg(long, hide = true)]
        force_package_mode: bool,

        /// Print detected audio input devices (one per line) and exit.
        /// Used internally by the TUI to probe devices in a subprocess, so
        /// an ALSA hang or crash during probing can't take the TUI with it.
        #[arg(long, hide = true)]
        probe_audio_devices: bool,
    },

    /// Open the graphical settings
    ///
    /// On Omarchy this opens the Settings panel. On other desktops (GNOME,
    /// KDE, Sway and others) it opens the settings window, which needs the
    /// GTK4 window package (voxtype-meetings-gtk4). With neither, or with no
    /// display, it runs `voxtype configure` in this terminal instead.
    ///
    /// Examples:
    ///   voxtype settings
    ///   voxtype settings --section Audio
    ///   voxtype settings --setup cloud
    Settings {
        /// Open on this section, such as Audio, Output or Profiles
        #[arg(long, value_name = "NAME")]
        section: Option<String>,

        /// Open the Engine section on the local or the cloud setup
        #[arg(long, value_name = "SETUP", value_parser = ["local", "cloud"])]
        setup: Option<String>,
    },

    /// Show daemon status (for Waybar/polybar integration)
    Status {
        /// Continuously output status changes as JSON (for Waybar exec)
        #[arg(long)]
        follow: bool,

        /// Output format: "text" (default) or "json" (for Waybar)
        #[arg(long, default_value = "text")]
        format: String,

        /// Include extended info in JSON (model, device, backend)
        #[arg(long)]
        extended: bool,

        /// Icon theme for JSON output (emoji, nerd-font, material, phosphor, codicons, omarchy, minimal, dots, arrows, text, or path to custom theme)
        #[arg(long, value_name = "THEME")]
        icon_theme: Option<String>,
    },

    /// Show dictation stats (words, WPM) parsed from the journal
    Stats {
        /// How many recent dictations to list
        #[arg(long, default_value_t = 10)]
        lines: usize,

        /// Output format: "text" (default) or "json"
        #[arg(long, default_value = "text")]
        format: String,
    },

    /// Control recording from external sources (compositor keybindings, scripts)
    Record {
        #[command(subcommand)]
        action: RecordAction,
    },

    /// Meeting transcription mode
    ///
    /// Continuous meeting transcription with chunked processing,
    /// speaker attribution, and export capabilities.
    Meeting {
        #[command(subcommand)]
        action: MeetingAction,
    },

    /// Paste your last dictation again, into the focused window
    ///
    /// For when the text went to the wrong window, or you need it twice.
    /// Made for a keybinding:
    ///
    ///   bind = CTRL ALT, V, exec, voxtype paste-last
    ///
    /// The text comes from history, so history must be on (`voxtype history
    /// enable`). When it cannot paste, it says why in a desktop notification,
    /// since a keybinding has no terminal to print to. The same as `voxtype
    /// history paste last`, plus that notification.
    PasteLast {
        /// Wait this long before typing, so the binding's keys are released
        #[arg(long, value_name = "MS", default_value_t = 150)]
        delay_ms: u64,
    },

    /// Voxtype Cloud: start the free tier, check credentials and usage
    #[command(after_help = super::CLOUD_AFTER_HELP)]
    Cloud {
        #[command(subcommand)]
        action: CloudAction,
    },

    /// Recover, search and manage dictation history
    #[command(after_help = super::HISTORY_AFTER_HELP)]
    History {
        #[command(subcommand)]
        action: Option<HistoryAction>,

        /// Machine-readable output (accepted by every subcommand)
        #[arg(long, global = true)]
        json: bool,

        /// Number of recent dictations to show
        #[arg(short = 'n', long, default_value_t = 20)]
        limit: usize,

        /// Only unsuccessful dictations
        #[arg(long)]
        failed: bool,
    },

    /// Teach [text.replacements] from an edited dictation
    ///
    /// Diffs the corrected text against the last transcript and merges
    /// only word/phrase replacements into the config file. Inserts and
    /// deletes are ignored. Low-similarity selections are refused so a
    /// random highlight cannot poison the dictionary.
    #[command(long_about = "\
        Teach [text.replacements] from an edited dictation\n\n\
        Reads the corrected text (Wayland primary selection by default, \
        falling back to the clipboard), diffs it against the last \
        transcript, and writes replace-opcode phrases into \
        [text.replacements], preserving comments.\n\n\
        The last transcript is the file the daemon writes after each \
        dictation ($XDG_RUNTIME_DIR/voxtype/last-transcript). If that \
        file is missing, the last tracing line `Transcribed: \"...\"` \
        is parsed from `journalctl --user -u voxtype`.\n\n\
        Exit codes: 0 on success (including identical text or \
        insert/delete-only diffs), 1 when the selection is empty, no \
        last transcript exists, or similarity is below 0.35.\n\n\
        Examples:\n  \
        voxtype learn\n  \
        voxtype learn --from-selection\n  \
        voxtype learn --from-clipboard\n  \
        echo 'Het Omarchy menu doet het niet.' | voxtype learn --from-stdin\n\n\
        Hyprland: bind = SUPER SHIFT, F12, exec, voxtype learn --from-selection")]
    Learn {
        /// Read corrected text from the Wayland primary selection (default).
        /// Falls back to the clipboard if the selection is empty.
        #[arg(long)]
        from_selection: bool,

        /// Read corrected text from the clipboard
        #[arg(long, conflicts_with = "from_selection")]
        from_clipboard: bool,

        /// Read corrected text from stdin
        #[arg(long, conflicts_with_all = ["from_selection", "from_clipboard"])]
        from_stdin: bool,
    },

    /// Check for updates
    CheckUpdate,
}
