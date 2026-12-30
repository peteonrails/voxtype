//! Voxtype: Push-to-talk voice-to-text for Linux
//!
//! This library provides the core functionality for:
//! - Detecting hotkey presses via evdev (kernel-level, works on all compositors)
//! - Capturing audio via cpal (supports PipeWire, PulseAudio, ALSA)
//! - Transcribing speech using whisper.cpp (fast, local, offline)
//! - Processing text (punctuation, replacements, optional LLM post-processing)
//! - Outputting text via wtype/dotool/ydotool/clipboard fallback chain
//!
//! # Architecture
//!
//! ```text
//!                            ┌─────────────────────────────────────┐
//!                            │              Daemon                 │
//!                            └─────────────────────────────────────┘
//!                                            │
//!                   ┌────────────────────────┼────────────────────────┐
//!                   │                        │                        │
//!                   ▼                        ▼                        ▼
//!          ┌──────────────┐         ┌──────────────┐         ┌──────────────┐
//!          │    Hotkey    │         │    Audio     │         │    State     │
//!          │   (evdev)    │         │    (cpal)    │         │   Manager    │
//!          └──────────────┘         └──────────────┘         └──────────────┘
//!                   │                        │
//!                   │  key press             │ audio samples
//!                   │  key release           │
//!                   ▼                        ▼
//!          ┌─────────────────────────────────────────────────────────────────┐
//!          │                        Recording Flow                           │
//!          │  [Press] ──▶ Start Recording ──▶ [Release] ──▶ Stop & Process   │
//!          └─────────────────────────────────────────────────────────────────┘
//!                                            │
//!                                            ▼
//!                                   ┌──────────────┐
//!                                   │   Whisper    │
//!                                   │ (whisper-rs) │
//!                                   └──────────────┘
//!                                            │
//!                                            ▼ raw text
//!                                   ┌──────────────┐
//!                                   │     Text     │
//!                                   │  Processing  │
//!                                   └──────────────┘
//!                                            │
//!                                            ▼ processed text
//!                                   ┌──────────────┐
//!                                   │ Post-Process │ (optional: LLM cleanup)
//!                                   │   Command    │
//!                                   └──────────────┘
//!                                            │
//!                                            ▼ final text
//!                                   ┌──────────────┐
//!                                   │  Pre-Output  │ (optional: compositor hook)
//!                                   │    Hook      │
//!                                   └──────────────┘
//!                                            │
//!                                            ▼
//!                                   ┌──────────────┐
//!                                   │    Output    │
//!                                   │wtype/dotool/ │
//!                                   │ydotool/clip  │
//!                                   └──────────────┘
//!                                            │
//!                                            ▼
//!                                   ┌──────────────┐
//!                                   │ Post-Output  │ (optional: compositor hook)
//!                                   │    Hook      │
//!                                   └──────────────┘
//! ```

pub mod advisor;
pub mod audio;
pub mod calibration;
pub mod cli;
pub mod cloud;
pub mod config;
pub mod config_set;
pub mod cpu;
pub mod daemon;
pub mod daemon_status;
pub mod dictate;
pub mod eager;
pub mod error;
pub mod failed_recording;
pub mod failure_notice;
pub mod first_run;
pub mod gpu_quarantine;
pub mod history;
#[cfg(target_os = "linux")]
pub mod hotkey;
#[cfg(target_os = "macos")]
pub mod hotkey_macos;
pub(crate) mod hotkey_matcher;
pub mod http;
pub mod language_selection;
pub mod llm;
pub mod lock;
pub mod logging;
pub mod meeting;
pub mod meeting_offer;
#[cfg(target_os = "macos")]
pub mod menubar;
pub mod model_catalog;
pub mod model_manager;
pub mod model_selection;
pub mod model_upgrade;
pub mod notification;
pub mod osd;
pub mod output;
pub mod process_identity;
pub mod recommend;
pub mod settings_view;
pub mod setup;
pub mod state;
pub mod status_json;
pub mod stt_api;
#[cfg(all(test, unix))]
pub(crate) mod test_support;
pub mod text;
pub mod transcribe;
#[cfg(target_os = "linux")]
pub mod tray;
pub mod trigger_watch;
pub mod tui;
pub mod vad;
pub mod window;

pub use cli::{
    AdviseAction, AssistantAction, CalendarAction, Cli, CloudAction, Commands, CompositorType,
    ConfigAction, DictateAction, DictateOutputMode, DictateStartArgs, HistoryAction, InfoAction,
    MeetingAction, OsdAction, OutputModeOverride, RecordAction, SetupAction, TodoistAction,
    TranscribeFormat,
};
pub use config::Config;
// At the crate root so `src/cli/` names it as `crate::TranscriptionEngine`,
// which also resolves when build.rs and xtask include that module alone.
pub use config::TranscriptionEngine;
pub use daemon::Daemon;
pub use error::{Result, VoxtypeError};
