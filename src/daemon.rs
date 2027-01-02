//! Daemon module - main event loop orchestration
//!
//! Coordinates the hotkey listener, audio capture, transcription,
//! and text output components.

use crate::audio::feedback::{AudioFeedback, SoundEvent};
use crate::audio::{self, AudioCapture};
use crate::config::{ActivationMode, Config, FileMode, OutputConfig, OutputMode};
use crate::eager::{self, EagerConfig};
use crate::error::Result;
#[cfg(target_os = "linux")]
use crate::hotkey::{self, HotkeyEvent};
#[cfg(target_os = "macos")]
use crate::hotkey_macos::{self as hotkey, HotkeyEvent};
use crate::lock::{InstanceLock, LockError};
use crate::meeting::worker::{MeetingWorker, Pair as MeetingPair};
use crate::meeting::{self, MeetingDaemon, MeetingEvent, StorageConfig};
use crate::model_catalog;
use crate::model_catalog::override_config;
use crate::model_manager::ModelManager;
use crate::notification::{self, Lifetime};
use crate::osd;
use crate::output;
use crate::output::post_process::PostProcessor;
use crate::output::streaming::StreamingSession;
use crate::output::TextOutput;
use crate::state::{ChunkResult, State};
use crate::text::vocabulary::Vocabularies;
use crate::text::TextProcessor;
use crate::transcribe::{IdleEvent, StreamHandle, StreamingEvent, Transcriber};
use crate::window;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::signal::unix::{signal, SignalKind};

mod cancel_recovery;
mod first_run;
mod setups;

pub use cancel_recovery::{RECOVER_RESULT_FILE, RECOVER_TRIGGER_FILE};

/// Runtime-directory marker holding the last model-load failure notified at
/// startup, so restarting into the same failure doesn't repeat the notice.
const STARTUP_FAILURE_MARKER: &str = "startup_failure_notice";

/// Send a desktop notification with optional engine icon
async fn send_notification(
    title: &str,
    body: &str,
    show_engine_icon: bool,
    engine: crate::config::TranscriptionEngine,
    urgency: &str,
) {
    send_notification_with_lifetime(
        title,
        body,
        show_engine_icon,
        engine,
        urgency,
        Lifetime::Millis(2000),
    )
    .await;
}

/// As `send_notification`, but the caller decides how long it stays on screen.
async fn send_notification_with_lifetime(
    title: &str,
    body: &str,
    show_engine_icon: bool,
    engine: crate::config::TranscriptionEngine,
    urgency: &str,
    lifetime: Lifetime,
) {
    // On Linux, add emoji to title. On macOS, use content image instead.
    #[cfg(target_os = "linux")]
    let title = if show_engine_icon {
        format!("{} {}", crate::output::engine_icon(engine), title)
    } else {
        title.to_string()
    };
    #[cfg(not(target_os = "linux"))]
    let title = title.to_string();

    #[cfg(target_os = "linux")]
    {
        // Through the notification module rather than straight to
        // notify-send: that module owns the --replace-id bookkeeping that
        // keeps every Voxtype notification in a single slot. Posting from
        // here directly is why status notifications carried on stacking on
        // KDE after #532, which only fixed the module.
        notification::send_status(&title, body, urgency, lifetime).await;
    }

    #[cfg(target_os = "macos")]
    {
        // terminal-notifier has no urgency or lifetime concept; ignore both.
        let _ = (urgency, lifetime);
        let engine_for_icon = if show_engine_icon { Some(engine) } else { None };
        notification::send_with_engine(&title, body, engine_for_icon).await;
    }
}

/// Take down the recording banner now that the recording has ended.
///
/// With stop notifications enabled the stop message replaces the banner in
/// place, which is smoother than closing one and posting another. Without
/// them nothing else would ever take the banner down, so it is closed.
async fn end_recording_notification(
    title: &str,
    body: &str,
    notification_config: &crate::config::NotificationConfig,
    engine: crate::config::TranscriptionEngine,
) {
    if notification_config.on_recording_stop {
        send_notification(
            title,
            body,
            notification_config.show_engine_icon,
            engine,
            &notification_config.urgency,
        )
        .await;
    } else {
        notification::close_persistent().await;
    }
}

/// Whether to announce that a dictation stops in `left` seconds, when
/// `announced` was the last number shown (`u64::MAX`: none yet). `replaces`: a
/// new notification takes the place of the one before it. terminal-notifier
/// would leave one more on the screen every second.
fn idle_notice_due(left: u64, announced: u64, replaces: bool) -> bool {
    left > 0 && left < announced && (replaces || announced == u64::MAX)
}

/// Time left before `max_duration` stops a recording, when it is close
/// enough to warn about: 30s ahead for caps of two minutes or more, 10s for
/// shorter ones, and never for caps under 30s, where a warning would arrive
/// within seconds of starting to speak.
fn cap_warning_due(elapsed: Duration, max_duration: Duration) -> Option<Duration> {
    let lead = if max_duration >= Duration::from_secs(120) {
        Duration::from_secs(30)
    } else if max_duration >= Duration::from_secs(30) {
        Duration::from_secs(10)
    } else {
        return None;
    };
    let left = max_duration.saturating_sub(elapsed);
    (left <= lead).then_some(left)
}

/// Whether a transcription task's `JoinError` means the engine that ran it
/// is suspect. A `JoinError` has exactly two causes: the daemon aborted the
/// task (a cancel — our own doing, the engine is fine) or the task panicked
/// (the engine's internal state is whatever the panic left behind). Only the
/// panic warrants discarding cached engine instances (#643).
fn join_error_poisons_engine(e: &tokio::task::JoinError) -> bool {
    !e.is_cancelled()
}

/// Decide whether a streaming capture must retain the full PCM buffer in
/// memory alongside chunk delivery (`CaptureRetention::Retain`) or can stream
/// chunks without retaining a duplicate full-recording buffer
/// (`CaptureRetention::ChannelOnly`, #953).
///
/// Full PCM retention stays on whenever any post-stop path may read the
/// captured buffer:
/// - `[streaming_recovery] enabled` (defaults to `true`): batch fallback on
///   streaming failure or empty stream with speech (and failed-audio saving if
///   that fallback also fails).
/// - `[output] streaming_final_pass`: re-transcribes the full buffered
///   recording via the batch path at stop. Kept conservative regardless of
///   `streaming_commit` so enabling `streaming_final_pass` never drops PCM.
/// - `needs_retained_audio`: caller-supplied flag for any other post-stop
///   consumer that requires the full PCM buffer.
///
/// A sentence mode session can last for hours and types as it goes, so its
/// recording is never kept nor transcribed again.
pub(crate) fn streaming_capture_retention(
    config: &Config,
    needs_retained_audio: bool,
) -> audio::CaptureRetention {
    if config.sentence_streaming().is_some() {
        return audio::CaptureRetention::ChannelOnly;
    }
    let recovery_enabled = config.streaming_recovery.unwrap_or_default().enabled;
    if recovery_enabled || config.output.streaming_final_pass || needs_retained_audio {
        audio::CaptureRetention::Retain
    } else {
        audio::CaptureRetention::ChannelOnly
    }
}

/// The tray state for a daemon state. "Ready" would be untrue while the
/// model the startup preload failed on has not loaded since, so idle shows
/// the tray's error state until a recording loads it.
#[cfg(target_os = "linux")]
fn tray_state_for(state_name: &str, model_failed_at_startup: bool) -> crate::tray::TrayState {
    use crate::tray::TrayState;
    match TrayState::from_state_name(state_name) {
        TrayState::Idle if model_failed_at_startup => TrayState::Error,
        state => state,
    }
}

/// Write state to file for external integrations (e.g., Waybar)
fn write_state_file(path: &PathBuf, state: &str) {
    // Ensure parent directory exists
    if let Some(parent) = path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            tracing::warn!("Failed to create state file directory: {}", e);
            return;
        }
    }

    // Write to a sibling and rename, rather than writing in place.
    // std::fs::write truncates before it writes, so a reader polling this
    // file - waybar runs `voxtype status --follow` against it - can catch the
    // empty window and read "" as the state. rename(2) is atomic within a
    // filesystem, so a reader sees either the old contents or the new.
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    if let Err(e) = std::fs::write(&tmp, state) {
        tracing::warn!("Failed to write state file: {}", e);
        return;
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        tracing::warn!("Failed to replace state file: {}", e);
        let _ = std::fs::remove_file(&tmp);
    } else {
        tracing::trace!("State file updated: {}", state);
    }
}

/// Remove state file on shutdown
/// Path of the marker that tells OSD frontends to stay hidden for the
/// recording in flight. Written when a recording starts with `--no-osd`,
/// removed when the daemon returns to idle.
///
/// A marker file rather than a state-file value on purpose: the status JSON
/// contract went stable in 1.0.0, and Waybar, `status --follow`, and every
/// other consumer must keep seeing the real state. Only the OSD frontends
/// read this.
fn osd_suppressed_path() -> PathBuf {
    Config::runtime_dir().join("osd_suppressed")
}

fn set_osd_suppressed(suppressed: bool) {
    set_osd_suppressed_at(&osd_suppressed_path(), suppressed);
}

/// Path-taking half of `set_osd_suppressed`, so the marker lifecycle is
/// testable without mocking `Config::runtime_dir()`.
fn set_osd_suppressed_at(path: &Path, suppressed: bool) {
    if suppressed {
        if let Err(e) = std::fs::write(path, "1") {
            tracing::warn!("Failed to write OSD suppression marker: {}", e);
        }
    } else if path.exists() {
        if let Err(e) = std::fs::remove_file(path) {
            tracing::warn!("Failed to clear OSD suppression marker: {}", e);
        }
    }
}

fn cleanup_state_file(path: &PathBuf) {
    if path.exists() {
        if let Err(e) = std::fs::remove_file(path) {
            tracing::warn!("Failed to remove state file: {}", e);
        }
    }
}

/// Write PID file for external control via signals
fn write_pid_file() -> Option<PathBuf> {
    let pid_path = Config::runtime_dir().join("pid");

    // Ensure parent directory exists
    if let Some(parent) = pid_path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            tracing::warn!("Failed to create PID file directory: {}", e);
            return None;
        }
    }

    let pid = std::process::id();
    if let Err(e) = std::fs::write(&pid_path, pid.to_string()) {
        tracing::warn!("Failed to write PID file: {}", e);
        return None;
    }

    tracing::debug!("PID file written: {:?} (pid={})", pid_path, pid);
    Some(pid_path)
}

/// Check if lockfile is stale (unlocked and PID no longer running) and remove it if so.
#[cfg(all(test, unix))]
fn cleanup_stale_lockfile(lock_path: &std::path::Path) -> bool {
    crate::lock::remove_stale_if_unlocked(lock_path, None)
}

/// `[output] streaming_final_pass`: transcribe a buffered streaming
/// session's whole recording with the engine's batch path, which sees the
/// audio on both sides of every word. The streamed transcript is returned
/// instead when the pass fails or finds no words.
fn final_pass(transcriber: &dyn Transcriber, samples: &[f32], streamed: String) -> String {
    let started = std::time::Instant::now();
    match transcriber.transcribe(samples) {
        Ok(text) if !text.trim().is_empty() => {
            tracing::info!(
                "Final pass: {:.1}s transcribed again in {}ms",
                samples.len() as f32 / 16_000.0,
                started.elapsed().as_millis()
            );
            text
        }
        Ok(_) => {
            tracing::warn!("Final pass found no words; keeping the streamed transcript");
            streamed
        }
        Err(error) => {
            tracing::warn!("Final pass failed ({error}); keeping the streamed transcript");
            streamed
        }
    }
}

/// Take the single-instance lock in `runtime_dir`, recovering a stale one
/// left by a daemon that crashed or exited into a `<defunct>` zombie state.
///
/// This must be the daemon's first shared-state action. Everything else it
/// touches at startup (PID file, OSD audio socket, cancel/override files,
/// meeting state) belongs to whichever instance is already running, so a
/// refused second instance has to leave before touching any of it.
fn acquire_instance_lock(runtime_dir: &std::path::Path) -> Result<InstanceLock> {
    std::fs::create_dir_all(runtime_dir).map_err(|e| {
        crate::error::VoxtypeError::Config(format!(
            "Failed to create runtime directory {:?}: {}",
            runtime_dir, e
        ))
    })?;

    let lock_path = runtime_dir.join("voxtype.lock");
    match InstanceLock::acquire(&lock_path) {
        Ok(lock) => {
            tracing::debug!("Acquired instance lock at {:?}", lock_path);
            Ok(lock)
        }
        Err(LockError::AlreadyRunning) => {
            tracing::error!("Failed to acquire lock: another voxtype instance is already running");
            Err(crate::error::VoxtypeError::Config(
                "Another voxtype instance is already running".to_string(),
            ))
        }
        Err(LockError::Io(e)) => {
            tracing::error!("Failed to acquire lock at {:?}: {}", lock_path, e);
            Err(crate::error::VoxtypeError::Config(format!(
                "Failed to acquire lock at {:?}: {}",
                lock_path, e
            )))
        }
    }
}

/// Return heap memory freed by a model unload to the kernel.
///
/// glibc keeps freed heap memory for reuse rather than giving it back, so an
/// on-demand model left its full footprint resident after it was dropped.
/// Measured with on-demand Parakeet on a CPU build: 1976 MB resident after two
/// transcriptions, 52 MB after trimming. Memory a GPU runtime keeps for the
/// life of the process (ROCm/MIGraphX libraries and staging buffers) is not
/// heap and is unaffected; only a separate transcription process frees that,
/// which today is Whisper's `gpu_isolation`.
fn release_freed_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: malloc_trim only releases free heap pages; it has no
    // preconditions and does not touch live allocations.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// Remove PID file on shutdown
fn cleanup_pid_file(path: &PathBuf) {
    if path.exists() {
        if let Err(e) = std::fs::remove_file(path) {
            tracing::warn!("Failed to remove PID file: {}", e);
        }
    }
}

/// Check if cancel has been requested (via file trigger)
fn check_cancel_requested() -> bool {
    let cancel_file = Config::runtime_dir().join("cancel");
    if cancel_file.exists() {
        // Remove the file to acknowledge the cancel
        let _ = std::fs::remove_file(&cancel_file);
        true
    } else {
        false
    }
}

/// Written by `voxtype record stop --no-post-process` (or toggle-stop) to skip
/// post-processing or abandon an in-flight post-process command (#924).
pub const SKIP_POST_PROCESS_FILE: &str = "skip_post_process";

/// Check and consume a pending skip-post-process trigger file (#924).
fn check_skip_post_process_requested() -> bool {
    let skip_file = Config::runtime_dir().join(SKIP_POST_PROCESS_FILE);
    if skip_file.exists() {
        let _ = std::fs::remove_file(&skip_file);
        true
    } else {
        false
    }
}

/// Drop a leftover `skip_post_process` trigger before a recording starts,
/// keeping one issued after this start request (same ordering rule as cancel).
fn discard_stale_skip_post_process(start_at: Option<u128>) {
    let skip_file = Config::runtime_dir().join(SKIP_POST_PROCESS_FILE);
    if !skip_file.exists() {
        return;
    }
    if cancel_targets_start(start_at, read_trigger_stamp(&skip_file)) {
        tracing::debug!("Skip-post-process was issued after this start request; keeping it");
        return;
    }
    let _ = std::fs::remove_file(&skip_file);
}

/// Poll for `record cancel` or `record stop --no-post-process` triggers while
/// a post-processing command is running (#924).
async fn wait_for_post_process_control() -> crate::output::post_process::PostProcessControl {
    let mut tick = tokio::time::interval(Duration::from_millis(50));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        if check_cancel_requested() {
            return crate::output::post_process::PostProcessControl::Cancel;
        }
        if check_skip_post_process_requested() {
            return crate::output::post_process::PostProcessControl::Skip;
        }
    }
}

/// Result of running the post-processing stage on a finalized transcript.
enum PostProcessStageOutcome {
    Text(String),
    Cancelled,
}

/// Whether a pending `record cancel` has a session to act on. Idle and
/// outputting states are left alone: a trigger written while idle is
/// consumed when the next capture starts (#606), not by this path.
fn cancel_applies_to(state: &State) -> bool {
    state.is_recording() || matches!(state, State::Transcribing { .. })
}

/// Written by `voxtype record start` (and a toggle that starts) just before
/// it signals the daemon, stamped with [`trigger_stamp`].
pub const START_REQUEST_FILE: &str = "start_requested";

/// Capacity, in chunks, of the channel feeding captured audio to a streaming
/// backend. The sliding-window engine only drains it between inference
/// passes, so it must hold at least one pass worth of audio or the overflow
/// is dropped by `try_send` and never reaches the transcript. Chunk size is
/// set by the audio backend, not by us: through PipeWire's ALSA plugin a
/// chunk can be ~2-3 ms, so the previous 64 held only ~0.15 s against a
/// ~0.6 s Whisper pass. 8192 chunks is ~20 s at that size (more with larger
/// chunks), a few MB at most, and recordings are capped by
/// `max_duration_secs` anyway.
const STREAMING_TAP_CAPACITY: usize = 8192;

/// Wall-clock nanoseconds, the content of the `cancel` and
/// [`START_REQUEST_FILE`] triggers. Both are written by separate CLI
/// processes, so only the realtime clock orders them.
pub fn trigger_stamp() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
        .to_string()
}

fn read_trigger_stamp(path: &std::path::Path) -> Option<u128> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// The start-request marker for the signal being handled. It stays on disk
/// until this is dropped, after the start has run: while it exists a
/// `record cancel` knows a start is in flight even though the state file
/// does not say "recording" yet.
struct StartRequest {
    issued_at: Option<u128>,
}

impl StartRequest {
    fn read() -> Self {
        Self {
            issued_at: read_trigger_stamp(&Config::runtime_dir().join(START_REQUEST_FILE)),
        }
    }
}

impl Drop for StartRequest {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(Config::runtime_dir().join(START_REQUEST_FILE));
    }
}

/// Whether a cancel stamped `cancel_at` was issued for the start requested at
/// `start_at`. A cancel from before the request, or one carrying no stamp,
/// is a leftover from an idle `record cancel` and must not touch the new
/// recording (#606).
fn cancel_targets_start(start_at: Option<u128>, cancel_at: Option<u128>) -> bool {
    matches!((start_at, cancel_at), (Some(start), Some(cancel)) if cancel >= start)
}

/// Drop a leftover cancel trigger before a recording starts, keeping one
/// issued after this recording was requested. `record start; record cancel`
/// sent back to back can put the cancel on disk before the daemon has acted
/// on the start signal; the recording poll then applies it once capture is
/// live.
fn discard_stale_cancel(start_at: Option<u128>) {
    let cancel_file = Config::runtime_dir().join("cancel");
    if !cancel_file.exists() {
        return;
    }
    if cancel_targets_start(start_at, read_trigger_stamp(&cancel_file)) {
        tracing::debug!("Cancel was issued after this start request; applying it");
        return;
    }
    let _ = std::fs::remove_file(&cancel_file);
}

/// Read and consume the output mode override file
/// Returns the override mode if the file exists and is valid, None otherwise
/// Output mode override result, which may include a file path for file mode
#[derive(Debug, PartialEq)]
enum OutputOverride {
    Mode(OutputMode),
    FileWithPath(PathBuf),
}

/// Where this recording's transcript would land, without consuming anything.
///
/// The output override is only read once transcription succeeds, so the paths
/// that bail out earlier (too short, no speech) do not know the transcript
/// path and cannot report an outcome. This peeks the pending override so those
/// paths can still publish a completion sidecar, leaving the sentinel for the
/// normal consuming read.
fn peek_file_output_path(config: &Config) -> Option<PathBuf> {
    let override_file = Config::runtime_dir().join("output_mode_override");
    let pending = std::fs::read_to_string(&override_file).ok();
    match pending.as_deref().map(str::trim) {
        Some(value) => {
            if let Some(path) = value.strip_prefix("file:") {
                let path = path.trim();
                if !path.is_empty() {
                    return Some(PathBuf::from(path));
                }
                return config.output.file_path.clone();
            }
            // A non-file override wins over the configured mode.
            None
        }
        None => {
            if config.output.mode == OutputMode::File {
                config.output.file_path.clone()
            } else {
                None
            }
        }
    }
}

/// Parse the trimmed body of an `output_mode_override` value.
fn parse_output_mode_override_value(trimmed: &str) -> Option<OutputOverride> {
    // Check for file mode with path: "file:/path/to/file.txt"
    if let Some(path) = trimmed.strip_prefix("file:") {
        let path = path.trim();
        if path.is_empty() {
            tracing::warn!("Output mode override 'file:' has empty path");
            return Some(OutputOverride::Mode(OutputMode::File));
        }
        tracing::info!("Using output mode override: file with path {:?}", path);
        return Some(OutputOverride::FileWithPath(PathBuf::from(path)));
    }

    match trimmed {
        "type" => {
            tracing::info!("Using output mode override: type");
            Some(OutputOverride::Mode(OutputMode::Type))
        }
        "clipboard" => {
            tracing::info!("Using output mode override: clipboard");
            Some(OutputOverride::Mode(OutputMode::Clipboard))
        }
        "paste" => {
            tracing::info!("Using output mode override: paste");
            Some(OutputOverride::Mode(OutputMode::Paste))
        }
        "file" => {
            tracing::info!("Using output mode override: file (using config path)");
            Some(OutputOverride::Mode(OutputMode::File))
        }
        other => {
            tracing::warn!("Invalid output mode override: {:?}", other);
            None
        }
    }
}

/// Read and consume the output mode override file
/// Format: "type", "clipboard", "paste", "file", or "file:/path/to/file.txt"
fn read_output_mode_override() -> Option<OutputOverride> {
    let override_file = Config::runtime_dir().join("output_mode_override");
    if !override_file.exists() {
        return None;
    }

    let content = match std::fs::read_to_string(&override_file) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("Failed to read output mode override file: {}", e);
            return None;
        }
    };

    // Consume the file (delete it after reading)
    if let Err(e) = std::fs::remove_file(&override_file) {
        tracing::warn!("Failed to remove output mode override file: {}", e);
    }

    parse_output_mode_override_value(content.trim())
}

/// The settings a profile's `post_process_command` runs with: the profile's
/// command and timeout, and the main `[output.post_process]` whitespace and
/// edit-list settings.
fn profile_post_process_config(
    base: Option<&crate::config::PostProcessConfig>,
    command: &str,
    timeout_ms: u64,
) -> crate::config::PostProcessConfig {
    crate::config::PostProcessConfig {
        command: command.to_string(),
        timeout_ms,
        trim: base.is_none_or(|config| config.trim),
        fallback_on_empty: true,
        edit_list: base.is_some_and(|config| config.edit_list),
        ..Default::default()
    }
}

/// Fold a per-recording output override into the configuration used to build
/// a streaming session's output chain.
fn apply_output_override(
    base: &OutputConfig,
    override_mode: Option<OutputOverride>,
) -> OutputConfig {
    let mut config = base.clone();
    match override_mode {
        Some(OutputOverride::FileWithPath(path)) => {
            config.mode = OutputMode::File;
            config.file_path = Some(path);
        }
        Some(OutputOverride::Mode(mode)) => {
            config.mode = mode;
        }
        None => {}
    }
    config
}

/// Why a session that revises live partials stopped when one of them could
/// not be typed or revised at the cursor. `setting` turns live partials off
/// (see `StreamingTranscriber::revises_typed_partials`).
fn live_partial_output_error(error: &impl std::fmt::Display, setting: &str) -> String {
    format!(
        "Streaming output stopped because voxtype could not type or revise the live \
         partial at the cursor: {error}. Live partials need wtype, dotool or ydotool to \
         type and send BackSpace in the focused window; {setting} types only committed \
         segments."
    )
}

/// Every override file a single recording can carry, in the runtime dir.
const RECORDING_OVERRIDE_FILES: [&str; 9] = [
    "output_mode_override",
    "model_override",
    "language_override",
    "profile_override",
    "auto_submit_override",
    "shift_enter_override",
    "smart_auto_submit_override",
    "post_process_override",
    SKIP_POST_PROCESS_FILE,
];

fn discard_recording_overrides_in(runtime_dir: &std::path::Path) {
    for name in RECORDING_OVERRIDE_FILES {
        let _ = std::fs::remove_file(runtime_dir.join(name));
    }
}

/// Remove what a previous daemon left behind for a recording it never
/// finished. A daemon killed mid-recording (SIGKILL, OOM, a crash) never
/// consumes the overrides `voxtype record start` wrote for it, so the next
/// daemon would apply them to its first recording, even one started from
/// the hotkey (#853). Its state file also keeps the dead daemon's last word,
/// which `voxtype status` reports and `record toggle` acts on until this
/// daemon writes "idle" once the model has loaded.
///
/// Call it after the instance lock is held, so a second `voxtype daemon`
/// that is about to fail cannot wipe a live daemon's overrides, and before
/// the PID file is written. `voxtype record` writes no override until the
/// PID file names a live daemon, so an override meant for a recording on
/// this daemon is written after this sweep and survives it.
fn clear_previous_daemon_files(runtime_dir: &Path, state_file: Option<&Path>) {
    discard_recording_overrides_in(runtime_dir);
    for name in [
        "no_osd_override",
        "no_feedback_override",
        "cancel",
        RECOVER_TRIGGER_FILE,
        RECOVER_RESULT_FILE,
        START_REQUEST_FILE,
    ] {
        let _ = std::fs::remove_file(runtime_dir.join(name));
    }
    if let Some(path) = state_file {
        let _ = std::fs::remove_file(path);
    }
}

/// Read and consume the profile override file
/// Returns the profile name if the file exists and is valid, None otherwise.
/// Only `Daemon::recording_profile` and `prepare_for_recording` call this:
/// the daemon keeps the name for the rest of the recording, because the
/// file is gone after the first read (#1097).
fn read_profile_override() -> Option<String> {
    let profile_file = Config::runtime_dir().join("profile_override");
    if !profile_file.exists() {
        return None;
    }

    let content = match std::fs::read_to_string(&profile_file) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("Failed to read profile override file: {}", e);
            return None;
        }
    };

    // Consume the file (delete it after reading)
    if let Err(e) = std::fs::remove_file(&profile_file) {
        tracing::warn!("Failed to remove profile override file: {}", e);
    }

    let profile_name = content.trim().to_string();
    if profile_name.is_empty() {
        return None;
    }

    tracing::info!("Using profile override: {}", profile_name);
    Some(profile_name)
}

/// The profile `voxtype record start --profile` named for the next
/// recording, without consuming the file: the setup is chosen from it before
/// `prepare_for_recording` reads it for the rest of the recording.
fn peek_profile_override() -> Option<String> {
    std::fs::read_to_string(Config::runtime_dir().join("profile_override"))
        .ok()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
}

/// Remove the profile override file if it exists (for cleanup on cancel/error)
fn cleanup_profile_override() {
    let profile_file = Config::runtime_dir().join("profile_override");
    let _ = std::fs::remove_file(&profile_file);
}

/// Write a profile override file so the daemon uses the named profile for post-processing.
/// Same mechanism as `voxtype record start --profile <name>`.
fn write_profile_override(profile_name: &str) {
    let profile_file = Config::runtime_dir().join("profile_override");
    if let Err(e) = std::fs::write(&profile_file, profile_name) {
        tracing::warn!("Failed to write profile override: {}", e);
    } else {
        tracing::info!("Profile modifier activated: {}", profile_name);
    }
}

/// Read and consume a boolean override file from the runtime directory.
/// Returns Some(true) or Some(false) if the file exists and is valid, None otherwise.
fn read_bool_override(name: &str) -> Option<bool> {
    let override_file = Config::runtime_dir().join(format!("{}_override", name));
    if !override_file.exists() {
        return None;
    }

    let content = match std::fs::read_to_string(&override_file) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("Failed to read {} override file: {}", name, e);
            return None;
        }
    };

    if let Err(e) = std::fs::remove_file(&override_file) {
        tracing::warn!("Failed to remove {} override file: {}", name, e);
    }

    match content.trim() {
        "true" => {
            tracing::info!("Using {} override: true", name);
            Some(true)
        }
        "false" => {
            tracing::info!("Using {} override: false", name);
            Some(false)
        }
        other => {
            tracing::warn!("Invalid {} override value: {:?}", name, other);
            None
        }
    }
}

// === Meeting Mode IPC ===

/// A pending meeting-start trigger with optional title, diarization override
/// and the engine, model, language and URL choices.
struct MeetingStartTrigger {
    title: Option<String>,
    diarization: Option<String>,
    options: crate::config::MeetingStartOptions,
}

/// Read a file and return its trimmed contents, or None if missing or empty.
///
/// Logs read failures so transient FS / permission errors aren't silent: a
/// trigger file existing but being unreadable previously looked identical to
/// "no file" and would then be consumed by the caller's remove_file.
fn read_trimmed_nonempty(path: &std::path::Path) -> Option<String> {
    match std::fs::read_to_string(path) {
        Ok(contents) => {
            let trimmed = contents.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            tracing::warn!(path = %path.display(), error = %err, "Failed to read IPC trigger file");
            None
        }
    }
}

/// Allowed diarization backend override values from the CLI handler. Kept in
/// sync with the `value_parser` list on `MeetingAction::Start::diarization`.
const ALLOWED_DIARIZATION_OVERRIDES: &[&str] = &["simple", "ml", "hybrid"];

/// How long to wait for a resuming input device to deliver real samples
/// before starting anyway. Suspended PipeWire/ALSA sources take ~0.5s to
/// warm up; sources that emit exact digital silence (noise suppressors in
/// a quiet room) would otherwise stall forever.
const DEVICE_WARMUP_TIMEOUT: Duration = Duration::from_millis(1500);

/// Validate a diarization backend override against the allowlist.
///
/// The CLI's clap `value_parser` already rejects bad values at parse time, but
/// the daemon reads the trigger from a runtime file written by an arbitrary
/// process and shouldn't propagate unknown values. Returns `None` and logs a
/// warning for anything outside the allowlist; defense-in-depth against stale
/// trigger files, partial writes from older voxtype versions, or a malicious
/// writer with access to the user's `$XDG_RUNTIME_DIR`.
fn validate_diarization_override(value: String) -> Option<String> {
    if ALLOWED_DIARIZATION_OVERRIDES.contains(&value.as_str()) {
        Some(value)
    } else {
        tracing::warn!(
            value = %value,
            "Ignoring unknown diarization override; expected one of {:?}",
            ALLOWED_DIARIZATION_OVERRIDES
        );
        None
    }
}

/// Check for meeting start command (via file trigger)
fn check_meeting_start() -> Option<MeetingStartTrigger> {
    let runtime_dir = Config::runtime_dir();
    let start_file = runtime_dir.join("meeting_start");
    if !start_file.exists() {
        return None;
    }

    let title = read_trimmed_nonempty(&start_file);

    // Diarization override is written by the CLI handler before the start
    // trigger. Re-validate against the allowlist (see
    // `validate_diarization_override` for the rationale).
    let diarization_file = runtime_dir.join("meeting_start_diarization");
    let diarization =
        read_trimmed_nonempty(&diarization_file).and_then(validate_diarization_override);
    let _ = std::fs::remove_file(&diarization_file);

    // `meeting start --engine/--model/--language/--url`, written the same way.
    let options_file = runtime_dir.join("meeting_start_options");
    let options = read_trimmed_nonempty(&options_file)
        .and_then(|json| match serde_json::from_str(&json) {
            Ok(options) => Some(options),
            Err(e) => {
                tracing::warn!("Ignoring unreadable meeting start options: {}", e);
                None
            }
        })
        .unwrap_or_default();
    let _ = std::fs::remove_file(&options_file);

    // The start trigger stays on disk until `ack_meeting_start`, once the
    // meeting is recording or refused. While it exists a second
    // `voxtype meeting start` sees a start in flight and refuses, which it
    // cannot tell from the state file until the meeting is up.
    Some(MeetingStartTrigger {
        title,
        diarization,
        options,
    })
}

/// Acknowledge a meeting start trigger read by `check_meeting_start`.
fn ack_meeting_start() {
    let _ = std::fs::remove_file(Config::runtime_dir().join("meeting_start"));
}

/// 20 ms frames at 16 kHz, the unit `record_until_quiet` measures in
const TAIL_FRAME: usize = 320;
/// How many quiet frames in a row end the tail
const TAIL_QUIET_FRAMES: usize = 8;

/// The level below which a frame counts as quiet: three times the recording's
/// noise floor (its 10th-percentile frame), so it follows the mic's gain and
/// the room. Frames of digital silence at the start of a stream don't count,
/// or the floor would be 0. The cap keeps the bar under quiet speech in a
/// noisy room, and a recording too short to measure a floor gets the cap.
fn tail_quiet_threshold(frame_rms: &[f32]) -> f32 {
    const CAP: f32 = 0.05;
    let mut sorted: Vec<f32> = frame_rms.iter().copied().filter(|&f| f >= 1e-4).collect();
    if sorted.len() < TAIL_QUIET_FRAMES * 2 {
        return CAP;
    }
    sorted.sort_by(|a, b| a.total_cmp(b));
    (sorted[sorted.len() / 10] * 3.0).clamp(0.001, CAP)
}

/// Keeps recording after a stop until the mic goes quiet, for at most
/// `max_tail`, so a word still being spoken isn't cut off. When the speaker
/// had already stopped, the usual case, it returns at once. Returns the
/// samples captured so far; the capture's `stop` gives the rest.
async fn record_until_quiet(capture: &mut dyn AudioCapture, max_tail: Duration) -> Vec<f32> {
    let rms =
        |f: &[f32; TAIL_FRAME]| (f.iter().map(|s| s * s).sum::<f32>() / TAIL_FRAME as f32).sqrt();
    let mut samples = capture.get_samples().await;
    let mut frames: Vec<f32> = samples.as_chunks().0.iter().map(rms).collect();
    if frames.len() < TAIL_QUIET_FRAMES {
        return samples;
    }
    let threshold = tail_quiet_threshold(&frames);
    let started = std::time::Instant::now();
    while frames[frames.len() - TAIL_QUIET_FRAMES..]
        .iter()
        .any(|&f| f >= threshold)
        && started.elapsed() < max_tail
    {
        tokio::time::sleep(Duration::from_millis(20)).await;
        let measured = frames.len() * TAIL_FRAME;
        samples.extend(capture.get_samples().await);
        frames.extend(samples[measured..].as_chunks().0.iter().map(rms));
    }
    let tail = started.elapsed();
    if tail >= Duration::from_millis(20) {
        tracing::info!("Kept recording {} ms past the stop", tail.as_millis());
    }
    samples
}

/// Check for meeting stop command (via file trigger)
fn check_meeting_stop() -> bool {
    let stop_file = Config::runtime_dir().join("meeting_stop");
    if stop_file.exists() {
        let _ = std::fs::remove_file(&stop_file);
        true
    } else {
        false
    }
}

/// Check for meeting pause command (via file trigger)
fn check_meeting_pause() -> bool {
    let pause_file = Config::runtime_dir().join("meeting_pause");
    if pause_file.exists() {
        let _ = std::fs::remove_file(&pause_file);
        true
    } else {
        false
    }
}

/// Check for meeting resume command (via file trigger)
fn check_meeting_resume() -> bool {
    let resume_file = Config::runtime_dir().join("meeting_resume");
    if resume_file.exists() {
        let _ = std::fs::remove_file(&resume_file);
        true
    } else {
        false
    }
}

/// Check for a `meeting reassign` or `meeting annotate` (via file trigger).
/// The CLI has already stored the change; the daemon applies it to the
/// running meeting.
fn check_meeting_edit() -> bool {
    take_trigger("meeting_edit")
}

/// Check for a change to the running meeting's notes (via file trigger).
fn check_meeting_notes() -> bool {
    take_trigger("meeting_notes")
}

/// A `voxtype meeting soundcheck` request, consumed.
fn take_soundcheck_trigger() -> Option<meeting::soundcheck::Request> {
    let file = Config::runtime_dir().join(meeting::soundcheck::TRIGGER);
    let text = std::fs::read_to_string(&file).ok()?;
    let _ = std::fs::remove_file(&file);
    Some(meeting::soundcheck::Request::parse(&text))
}

/// A sound check the daemon is running.
struct Soundcheck {
    /// The meeting's capture, canceller and liveness guard included.
    opened: meeting::soundcheck::MeetingCapture,
    levels: Option<tokio::task::JoinHandle<()>>,
    deadline: std::time::Instant,
    /// The `running` event, re-sent when the check is extended.
    running: meeting::soundcheck::SoundcheckEvent,
}

/// The meeting named by a `meeting_summary_updated` trigger, taken.
fn take_summary_updated() -> Option<String> {
    let file = Config::runtime_dir().join(meeting::SUMMARY_UPDATED_TRIGGER);
    let id = std::fs::read_to_string(&file).ok()?;
    let _ = std::fs::remove_file(&file);
    meeting::MeetingId::parse(id.trim())
        .ok()
        .map(|id| id.to_string())
}

fn take_trigger(name: &str) -> bool {
    let file = Config::runtime_dir().join(name);
    if file.exists() {
        let _ = std::fs::remove_file(&file);
        true
    } else {
        false
    }
}

/// Clean up any stale meeting command files on startup
fn cleanup_meeting_files() {
    let runtime_dir = Config::runtime_dir();
    for name in &[
        "meeting_start",
        "meeting_start_diarization",
        "meeting_start_options",
        "meeting_stop",
        "meeting_pause",
        "meeting_resume",
        "meeting_edit",
        "meeting_notes",
        meeting::retitle::TRIGGER,
        meeting::notice::ACK_TRIGGER,
        meeting::SUMMARY_UPDATED_TRIGGER,
    ] {
        let file = runtime_dir.join(name);
        if file.exists() {
            let _ = std::fs::remove_file(&file);
        }
    }
}

/// Where meetings are stored, per `[meeting] storage_path`.
fn meeting_storage_config(config: &Config) -> StorageConfig {
    let storage_path = if config.meeting.storage_path == "auto" {
        Config::data_dir().join("meetings")
    } else {
        std::path::PathBuf::from(&config.meeting.storage_path)
    };
    StorageConfig {
        storage_path,
        retain_audio: config.meeting.retain_audio,
        max_meetings: 0,
        my_name: config.meeting.my_name.clone(),
    }
}

/// Mark meetings still active or paused as interrupted on daemon startup:
/// the daemon that recorded them crashed or was killed, so none of them
/// finished. `voxtype meeting recover` finishes or discards them.
fn cleanup_stale_meetings(config: &Config, resuming: Option<&meeting::MeetingId>) {
    match meeting::MeetingStorage::open(meeting_storage_config(config)) {
        Ok(storage) => match storage.interrupt_stale_meetings_except(resuming) {
            Ok(count) if count > 0 => {
                tracing::warn!(
                    "{} meeting(s) never finished (the daemon stopped while recording); see voxtype meeting recover",
                    count
                );
                // Reset meeting state file to idle
                let state_file = Config::runtime_dir().join("meeting_state");
                let _ = std::fs::write(&state_file, "idle");
            }
            Ok(_) => {}
            Err(e) => tracing::warn!("Failed to clean up stale meetings: {}", e),
        },
        Err(e) => tracing::warn!("Failed to open meeting storage for cleanup: {}", e),
    }
}

/// Write meeting state file for external integrations
fn write_meeting_state_file(path: &PathBuf, state: &str, meeting_id: Option<&str>) {
    let content = if let Some(id) = meeting_id {
        format!("{}\n{}", state, id)
    } else {
        state.to_string()
    };

    if let Err(e) = std::fs::write(path, content) {
        tracing::warn!("Failed to write meeting state file: {}", e);
    }
}

/// Terminal outcome of a file-mode transcription, published beside the
/// transcript as `<transcript>.done`.
///
/// The daemon's control surface is fire-and-forget: a client that asked for
/// file output has no way to learn that the recording finished, so it has to
/// poll the transcript until its own deadline expires. When no speech is
/// detected nothing is ever written and that deadline is the only thing that
/// ends the wait, reported to the user as a timeout, which it is not. This
/// sidecar is the missing completion signal: exactly one is written per
/// file-mode recording, and `voxtype record stop --wait` blocks on it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct TranscriptOutcome {
    /// `ok`, `empty`, or `error`.
    pub status: String,
    /// Characters written. Zero for `empty` and `error`.
    pub chars: usize,
    /// Present only for `error`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl TranscriptOutcome {
    pub fn ok(chars: usize) -> Self {
        Self {
            status: "ok".to_string(),
            chars,
            message: None,
        }
    }

    /// No speech survived voice-activity detection, so nothing was transcribed.
    pub fn empty() -> Self {
        Self {
            status: "empty".to_string(),
            chars: 0,
            message: None,
        }
    }

    pub fn error(message: &str) -> Self {
        Self {
            status: "error".to_string(),
            chars: 0,
            message: Some(message.to_string()),
        }
    }
}

/// Timing captured when recording stops, held on the daemon until the
/// transcription result arrives so `handle_transcription_result` can log
/// dictation stats (word count and WPM of the final text) (#777).
#[derive(Debug, Clone, Copy)]
struct DictationTiming {
    /// Total captured audio, from sample count.
    audio_secs: f32,
    /// Speech-only duration from voice-activity detection, if VAD ran.
    speech_secs: Option<f32>,
}

/// Word count of `text` for the dictation stats log: whitespace-separated
/// non-empty chunks.
fn count_words(text: &str) -> usize {
    text.split_whitespace().count()
}

/// The OSD outcome and notification text for text that ended up on the
/// clipboard because the input method found nowhere to type it. `None` for
/// an ordinary delivery.
fn copied_outcome(delivery: output::Delivery) -> Option<(osd::session::OutcomeKind, &'static str)> {
    match delivery {
        output::Delivery::Delivered => None,
        output::Delivery::CopiedNoTextField => Some((
            osd::session::OutcomeKind::CopiedNoTextField,
            "No text field had focus.",
        )),
        output::Delivery::CopiedPasswordField => Some((
            osd::session::OutcomeKind::CopiedPasswordField,
            "Not typed into a password field.",
        )),
        output::Delivery::CopiedWindowChanged => Some((
            osd::session::OutcomeKind::CopiedWindowChanged,
            "Original Hyprland window was not active for paste.",
        )),
    }
}

/// Whether the OSD will show a copied-to-clipboard outcome itself, so no
/// notification is needed. Only the Quickshell frontend reads `outcome.json`,
/// and it needs the state file (where `outcome.json` lives) and an OSD that
/// isn't suppressed for this session.
fn osd_shows_copied_outcome(
    osd: &osd::config::OsdConfig,
    has_state_file: bool,
    suppressed: bool,
) -> bool {
    osd.enabled
        && osd.frontend == osd::config::OsdFrontend::Quickshell
        && has_state_file
        && !suppressed
}

/// Path of the completion sidecar for a transcript.
pub fn result_sidecar_path(transcript: &std::path::Path) -> std::path::PathBuf {
    let mut sidecar = transcript.as_os_str().to_os_string();
    sidecar.push(".done");
    std::path::PathBuf::from(sidecar)
}

/// Publish `outcome` beside `transcript`, atomically and last.
///
/// Written after the transcript itself so a client that sees the sidecar can
/// read a complete transcript. Failure to write it is logged and otherwise
/// ignored: the transcription already succeeded, and a client that misses the
/// signal falls back to its own timeout.
fn write_result_sidecar(transcript: &std::path::Path, outcome: &TranscriptOutcome) {
    let sidecar = result_sidecar_path(transcript);
    let body = match serde_json::to_string(outcome) {
        Ok(json) => json,
        Err(e) => {
            tracing::warn!("Failed to encode transcript outcome: {}", e);
            return;
        }
    };
    let staged = temp_sibling(&sidecar);
    if let Err(e) = std::fs::write(&staged, format!("{}\n", body)) {
        tracing::warn!("Failed to stage transcript outcome {:?}: {}", staged, e);
        return;
    }
    if let Err(e) = std::fs::rename(&staged, &sidecar) {
        tracing::warn!("Failed to publish transcript outcome {:?}: {}", sidecar, e);
        let _ = std::fs::remove_file(&staged);
    }
}

/// Sibling temporary path used to stage an atomic transcript write.
///
/// Kept in the same directory as the target so the rename stays within one
/// filesystem. The pid keeps two daemons from colliding on it.
fn temp_sibling(path: &std::path::Path) -> std::path::PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "transcription".to_string());
    let mut staged = path.to_path_buf();
    staged.set_file_name(format!(".{}.{}.tmp", name, std::process::id()));
    staged
}

/// Write transcription to a file, respecting file_mode (overwrite or append)
async fn write_transcription_to_file(
    path: &std::path::Path,
    text: &str,
    file_mode: &FileMode,
) -> std::io::Result<()> {
    use tokio::io::AsyncWriteExt;

    // Create parent directories if needed
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent).await?;
        }
    }

    // An empty transcript (post-processing returned nothing with
    // fallback_on_empty off) writes nothing: overwrite still replaces the
    // previous transcript, with an empty file, so a reader can't take the old
    // text for this result, and append adds no blank line.
    let output_text = if text.is_empty() || text.ends_with('\n') {
        text.to_string()
    } else {
        format!("{}\n", text)
    };

    match file_mode {
        FileMode::Overwrite => {
            // Write through a sibling temporary file and rename, so a reader
            // polling for a non-empty transcript can never observe a partial
            // one. Programmatic consumers (OmaPilot, agent harnesses) return
            // the first non-empty read they get; a truncate-then-write would
            // hand them a half-written transcript.
            let temporary = temp_sibling(path);
            tokio::fs::write(&temporary, output_text).await?;
            if let Err(e) = tokio::fs::rename(&temporary, path).await {
                let _ = tokio::fs::remove_file(&temporary).await;
                return Err(e);
            }
        }
        FileMode::Append if output_text.is_empty() => {}
        FileMode::Append => {
            let mut file = tokio::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .await?;
            file.write_all(output_text.as_bytes()).await?;
            // tokio completes the write on a background thread; without the
            // flush a reader right after this returns can still see the old
            // file, and dropping the handle doesn't wait for it.
            file.flush().await?;
        }
    }

    Ok(())
}

/// Where a file-mode transcript ended up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileDelivery {
    Written,
    /// The write failed (error text) and the fallback chain took the text.
    FellBack(String),
    /// The write failed (error text) and nothing else could take the text.
    Lost(String),
}

/// Deliver a transcript to `path`, wrapped in the pre/post output hooks like
/// every other output mode, so a compositor submap entered for the recording
/// is always reset. When the write fails, `fallback` (the clipboard chain,
/// empty when `fallback_to_clipboard` is off) gets the text instead.
#[cfg(test)]
async fn deliver_to_file(
    path: &Path,
    text: &str,
    cfg: &crate::config::OutputConfig,
    fallback: &[Box<dyn TextOutput>],
) -> FileDelivery {
    deliver_to_file_observed(path, text, cfg, fallback, None).await
}

pub async fn deliver_to_file_observed(
    path: &Path,
    text: &str,
    cfg: &crate::config::OutputConfig,
    fallback: &[Box<dyn TextOutput>],
    history_context: Option<&crate::history::recorder::DeliveryContext>,
) -> FileDelivery {
    if let Some(cmd) = &cfg.pre_output_command {
        if let Err(e) = output::run_hook(cmd, "pre_output").await {
            tracing::warn!("{}", e);
        }
    }

    let delivery = match write_transcription_to_file(path, text, &cfg.file_mode).await {
        Ok(()) => FileDelivery::Written,
        Err(e) => {
            let err = e.to_string();
            tracing::error!("Failed to write transcription to {:?}: {}", path, err);
            let rescued = !fallback.is_empty()
                && output::output_with_fallback(
                    fallback,
                    text,
                    output::OutputOptions {
                        history_context,
                        pre_output_command: None,
                        post_output_command: None,
                        wait_for_modifier_release: false,
                        modifier_release_timeout: Duration::ZERO,
                    },
                )
                .await
                .is_ok();
            if rescued {
                tracing::warn!(
                    "Transcription for {:?} copied to the clipboard instead",
                    path
                );
                FileDelivery::FellBack(err)
            } else {
                FileDelivery::Lost(err)
            }
        }
    };

    // Always, even when nothing was delivered, matching output_with_fallback.
    if let Some(cmd) = &cfg.post_output_command {
        let outcome = match delivery {
            FileDelivery::Written | FileDelivery::FellBack(_) => output::PostOutputOutcome::Done,
            FileDelivery::Lost(_) => output::PostOutputOutcome::Error,
        };
        if let Err(e) = output::run_post_output_hook(cmd, outcome).await {
            tracing::warn!("{}", e);
        }
    }

    delivery
}

/// Read and consume the model override file
/// Returns the model name if the file exists, None otherwise
fn read_model_override() -> Option<String> {
    let override_file = Config::runtime_dir().join("model_override");
    if !override_file.exists() {
        return None;
    }

    let model_str = match std::fs::read_to_string(&override_file) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("Failed to read model override file: {}", e);
            return None;
        }
    };

    // Consume the file (delete it after reading)
    if let Err(e) = std::fs::remove_file(&override_file) {
        tracing::warn!("Failed to remove model override file: {}", e);
    }

    let model = model_str.trim().to_string();
    if model.is_empty() {
        None
    } else {
        tracing::info!("Model override requested: {}", model);
        Some(model)
    }
}

/// Read and consume the language override file written by
/// `voxtype record start --language` (#484).
fn read_language_override() -> Option<String> {
    let override_file = Config::runtime_dir().join("language_override");
    let language = std::fs::read_to_string(&override_file).ok()?;
    if let Err(e) = std::fs::remove_file(&override_file) {
        tracing::warn!("Failed to remove language override file: {}", e);
    }
    let language = language.trim().to_string();
    (!language.is_empty()).then(|| {
        tracing::info!("Language override requested: {}", language);
        language
    })
}

/// Whether a `voxtype record recover` trigger is waiting in the runtime dir.
fn check_recover_requested() -> bool {
    Config::runtime_dir().join(RECOVER_TRIGGER_FILE).exists()
}

/// Remove the `voxtype record recover` trigger file once the daemon has acted
/// on it (after writing `recover_result` on immediate rejection, or once
/// recovery transcription has been queued).
fn remove_recover_trigger() {
    let _ = std::fs::remove_file(Config::runtime_dir().join(RECOVER_TRIGGER_FILE));
}

/// The transcriber configuration a `record start --language` recording
/// runs with, and the name its transcriber is cached under.
#[derive(Debug, Clone)]
pub(crate) struct LanguageOverride {
    /// Model and language, e.g. "large-v3-turbo (language de)". Keys the
    /// override cache and names the transcriber in messages.
    key: String,
    config: Config,
}

/// Result type for transcription task
type TranscriptionResult = std::result::Result<String, crate::error::TranscribeError>;

/// Background construction of a transcriber.
type TranscriberLoadTask = tokio::task::JoinHandle<
    std::result::Result<Arc<dyn Transcriber>, crate::error::TranscribeError>,
>;

/// How a streaming session ended, for `end_streaming`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum StreamingEndReason {
    /// The backend sent `Ended` after delivering what it had.
    Completed,
    /// The backend failed, closed without `Ended`, or stalled past the stop
    /// watchdog. Carries the error to record and show, when there is one.
    Failed(Option<String>),
}

/// A finished dictation held back while the hotkey is down for the next one.
struct DeferredOutput {
    config: crate::config::OutputConfig,
    text: String,
    /// The transcription before text processing, for `show_edits`
    original: String,
    /// Its history entry, committed once the text is delivered
    history: Option<crate::history::recorder::Pending>,
    /// Start window pinned when the deferred dictation started recording
    start_window: Option<output::focus::PinnedWindow>,
}

/// Main daemon that orchestrates all components
#[cfg(test)]
type HistoryTestEagerLoop = (
    State,
    Arc<dyn Transcriber>,
    Arc<dyn Transcriber>,
    tokio::sync::mpsc::Receiver<HotkeyEvent>,
);

pub struct Daemon {
    /// The config of the dictation setup the next recording runs. See
    /// `setups` for the local, cloud and profile setups behind it.
    config: Config,
    setups: setups::Setups,
    first_run: first_run::FirstRun,
    pending_language: Option<Config>,
    /// When the `record start` being handled was issued, while that start
    /// runs. Lets a cancel racing the start signal survive the #606
    /// stale-cancel sweep.
    start_request: Option<u128>,
    config_path: Option<PathBuf>,
    state_file_path: Option<PathBuf>,
    pid_file_path: Option<PathBuf>,
    audio_feedback: Option<AudioFeedback>,
    text_processor: TextProcessor,
    /// False while the current recording's `--model` override produces text
    /// that is not known to be English, so English-only cleanup is skipped
    /// for it. See `override_text_is_english`.
    session_text_is_english: bool,
    /// The top-level and profile vocabularies, reloading `terms_file` on mtime
    /// change at recording start (#1194).
    vocabularies: Vocabularies,
    /// The `--profile` of the current recording, kept from its override
    /// file for every stage of the dictation. See `recording_profile`.
    recording_profile: Option<String>,
    /// The `--language` of the current recording, resolved against the
    /// engine and model it records with when it starts. `None` when the
    /// recording uses the configured language. See `prepare_for_recording`.
    recording_language: Option<LanguageOverride>,
    /// Per-recording override from `record start|toggle --post-process` or
    /// `--no-post-process` (#924). `None` follows `[output] post_process_enabled`.
    recording_post_process: Option<bool>,
    post_processor: Option<PostProcessor>,
    /// Last post-processed text and when it was produced, for context in subsequent dictations
    last_dictation: Option<(String, Instant)>,
    /// Audio level broadcaster for the OSD (None when disabled or bind failed)
    level_hub: Option<audio::levels::LevelHub>,
    /// Meeting transcript/status broadcaster for the meeting HUD (None if bind failed)
    meeting_event_hub: Option<meeting::MeetingEventHub>,
    /// The daemon's current view of the active (or most recently ended)
    /// meeting, mirrored into `meeting_event_hub`'s `hello` snapshot on every
    /// transition. Source of truth for the HUD; independent of the meeting
    /// state *file* (`write_meeting_state_file`), which exists for Waybar-
    /// style consumers that only want the plain-text status.
    meeting_hud: meeting::MeetingHudState,
    /// Active per-recording level emitter task; aborted when recording stops
    level_emitter_task: Option<tokio::task::JoinHandle<()>>,
    /// Tracks time-since-last-speech for the active recording, when
    /// silence-based auto-stop is armed (external-trigger sessions only —
    /// see `new_speech_tracker`). `None` when idle or not armed for this
    /// session. Read by the periodic silence check in the main loop.
    silence_tracker: Option<audio::levels::SpeechTracker>,
    /// Receiver for the one dead-input report produced by the active capture.
    dead_input_rx: Option<tokio::sync::mpsc::Receiver<audio::input_guard::DeadInputReport>>,
    /// Whether the currently-active recording was started via an external
    /// trigger (SIGUSR1 / `record start`) rather than the hotkey. Set in
    /// `start_recording_capture`/`start_streaming_capture`, read (and
    /// cleared) by `stop_active_recording` to decide whether to run
    /// `external_trigger_stop_command`.
    is_external_trigger: bool,
    /// Window that had keyboard focus when the current recording started,
    /// captured when `output.return_to_start_window` is enabled. Re-focused
    /// right before text output and consumed in the process, so cancel/
    /// error paths never re-focus a stale window.
    pinned_start_window: Option<output::focus::PinnedWindow>,
    /// Synthetic zero-level publisher that keeps the OSD visible while a
    /// streaming session is draining server-side after the mic stopped.
    /// Aborted in `end_streaming`.
    streaming_drain_pump: Option<tokio::task::JoinHandle<()>>,
    /// The running streaming session's `[output] streaming_preview_file`.
    /// Dropped (after a last flush) when the session ends; the file itself
    /// is emptied when the daemon goes idle, so it stays up while an
    /// `on_stop` transcript is post-processed and delivered.
    streaming_preview: Option<crate::output::preview::PreviewFile>,
    /// When an idle live dictation stops, and the seconds last announced.
    idle_stop: Option<(tokio::time::Instant, u64)>,
    /// Complete capture retained for a streaming session. AudioCapture keeps
    /// this independently of the backend tap so a failed stream can fall back
    /// to ordinary batch transcription.
    streaming_recovery_audio: Vec<f32>,
    /// Pre-roll samples at the front of `streaming_recovery_audio` (#1191).
    streaming_pre_roll_samples: usize,
    /// Open capture stream kept warm between dictations when
    /// `[audio] warm_mic_secs > 0` (#1191).
    warm_capture: Option<audio::pre_roll::WarmCapture>,
    /// Pre-roll sample count prepended to the currently recording take (#1191).
    current_take_pre_roll_samples: usize,
    /// Pre-roll sample count at the front of `State::Transcribing { audio }`,
    /// stripped before writing failed recordings (#1191).
    transcribing_pre_roll_samples: usize,
    /// Model override of the in-flight `State::Transcribing` take, preserved
    /// if the user cancels during transcription and later recovers (#1193).
    transcribing_model_override: Option<String>,
    /// Single-slot in-memory buffer for `voxtype record recover` (#1193).
    cancelled_take: cancel_recovery::CancelledTakeBuffer,
    /// In-memory output overrides restored from a recovered cancelled take,
    /// consulted before runtime override files so recovered takes never write
    /// anything back to disk (#1193).
    pending_output_overrides: Option<cancel_recovery::PendingOutputOverrides>,
    /// True while transcribing/delivering a take started by `record recover`
    /// so every exit path writes `recover_result` and `--wait` never hangs.
    recovering_cancelled_take: bool,
    #[cfg(test)]
    test_focused_app: Option<String>,
    /// Deadline armed when the microphone stops while the backend drains.
    /// An absolute deadline survives unrelated select! iterations.
    streaming_stop_deadline: Option<tokio::time::Instant>,
    /// File target selected when the streaming session began. Kept across the
    /// recovery handoff because a typing session consumes the runtime override
    /// at start. A buffered session leaves the override unread for the batch
    /// result path, so this stays `None` for it.
    streaming_recovery_file_output_path: Option<PathBuf>,
    /// The output chain a stop disowned, kept to type what the backend
    /// sends after the stop once the session ends (see `end_streaming`).
    disowned_streaming_chain: Option<Vec<Box<dyn TextOutput>>>,
    /// When the first stop request of the streaming session came, for the
    /// stop-to-delivery log line.
    streaming_stopped_at: Option<std::time::Instant>,

    /// OSD child supervisor task. Holds the JoinHandle so dropping it (on
    /// daemon shutdown) kill_on_drop's the spawned voxtype-osd process.
    osd_supervisor_task: Option<tokio::task::JoinHandle<()>>,
    #[cfg(target_os = "linux")]
    tray: Option<crate::tray::TrayRuntime>,
    // Model manager for multi-model support
    model_manager: Option<ModelManager>,
    // Rate-limits the notification for a microphone that won't open, so a
    // hotkey pressed again and again doesn't stack identical notices.
    capture_notices: crate::failure_notice::NoticeGate,
    // Same for a model that won't load.
    model_notices: crate::failure_notice::NoticeGate,
    // The startup preload failed and no recording has loaded the model since.
    // The tray shows its error state while this holds.
    model_failed_at_startup: bool,
    /// The GPU was quarantined when this daemon started, so its models may
    /// be on the CPU; they are reloaded once the quarantine ends.
    gpu_quarantined_at_start: bool,
    // Background task for loading model on-demand (or lazily reloading an
    // idle-unloaded resident local model in the background while recording).
    model_load_task: Option<
        tokio::task::JoinHandle<
            std::result::Result<Arc<dyn Transcriber>, crate::error::TranscribeError>,
        >,
    >,
    // Model name that a non-on-demand background Whisper reload in
    // `model_load_task` should be adopted under when it completes (#940).
    model_load_target: Option<String>,
    // Timestamp of the most recent dictation, streaming, meeting, API, or
    // model-load activity; drives `[inference] unload_after_idle_secs` (#940).
    last_activity_at: Instant,
    // A failed on-demand load that eager chunking took from `model_load_task`
    // during recording; recording stop reports it in the task's place (#1217).
    model_load_error: Option<crate::error::TranscribeError>,
    // Transcriber for the most recent `--model` override the active engine
    // can't serve (see `model_catalog::OverrideRoute::Separate`), keyed by
    // the override name. One slot: the default model stays loaded separately.
    override_cache: Option<(String, Arc<dyn Transcriber>)>,
    // Load of an override transcriber started when its recording began.
    override_load_task: Option<(String, TranscriberLoadTask)>,
    // Background task that spawns and prepares the gpu_isolation subprocess
    // worker. Awaited before transcription so audio capture can start
    // immediately while the worker loads its model in parallel.
    whisper_prepare_task: Option<tokio::task::JoinHandle<()>>,
    // Background task for transcription (allows cancel during transcription)
    transcription_task: Option<tokio::task::JoinHandle<TranscriptionResult>>,
    // Push-to-talk pipelining. The microphone keeps running from the end of
    // a recording until its transcription finishes, so a press in that
    // window records from where it left off instead of being dropped. Text
    // that finishes while the hotkey is held for the next dictation waits in
    // `deferred_output` until the release, so it doesn't land mid-sentence.
    standby_capture: Option<Box<dyn AudioCapture>>,
    deferred_output: Option<DeferredOutput>,
    hotkey_down: bool,
    // Transcriber Arc used for the in-flight transcription_task. Held so the
    // result handler can query language metadata (e.g. detected language for
    // keyboard-layout hints to eitype/dotool, see issue #180) after the task
    // completes. Cleared when transcription_task is taken.
    active_transcriber: Option<Arc<dyn Transcriber>>,
    // Exercise streaming startup/tap without opening an audio device.
    #[cfg(test)]
    history_test_capture: Option<Box<dyn AudioCapture>>,
    /// Stands in for the configured output methods in one batch delivery.
    #[cfg(test)]
    history_test_output_chain: Option<Vec<Box<dyn TextOutput>>>,
    /// Stands in for the output methods a streaming session types through.
    #[cfg(test)]
    history_test_streaming_chain: Option<Vec<Box<dyn TextOutput>>>,
    #[cfg(test)]
    history_test_eager_loop: Option<HistoryTestEagerLoop>,
    #[cfg(test)]
    history_test_next_capture: Option<Box<dyn AudioCapture>>,
    #[cfg(test)]
    history_test_completion_observer: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// Hotkey events for `run()` in place of a keyboard listener.
    #[cfg(test)]
    test_hotkey_events: Option<tokio::sync::mpsc::Receiver<HotkeyEvent>>,
    // Engine serving the current recording, after any `--model` override,
    // for the "Transcribed" log line.
    recording_engine: String,
    // Engine instance preloaded at startup when on_demand_loading is off.
    // Whisper draws its transcriber from model_manager instead; every other
    // engine clones from here. A field rather than a `run()` local so the
    // panic recovery in handle_transcription_result can discard a poisoned
    // instance (#643) — get_transcriber_for_recording re-creates it on the
    // next recording when it finds this empty.
    transcriber_preloaded: Option<Arc<dyn Transcriber>>,
    // Set at startup when `[whisper] gpu_required` found no GPU. The daemon
    // stays up until someone tries to dictate, then exits so the service
    // manager starts a process that lists the devices again.
    gpu_unavailable: Option<crate::error::TranscribeError>,
    // Timing for the dictation in flight (see DictationTiming). Set when
    // recording stops, consumed by handle_transcription_result (#777).
    dictation_timing: Option<DictationTiming>,
    // Whether in-process Whisper is bridged to the cloud while its model
    // downloads (0 not decided yet, 1 yes, 2 no). Decided once, at the first
    // dispatch, so the bridge that switches to local stays in charge.
    whisper_bridge: std::sync::atomic::AtomicU8,
    // Background tasks for eager chunk transcriptions (chunk_index, task)
    eager_chunk_tasks: Vec<(
        usize,
        tokio::task::JoinHandle<std::result::Result<String, crate::error::TranscribeError>>,
    )>,
    // A fresh Arc fences late blocking work from a cancelled eager recording.
    eager_decoded: Arc<std::sync::atomic::AtomicBool>,
    // Voice Activity Detection (filters silence-only recordings)
    vad: Option<Arc<dyn crate::vad::VoiceActivityDetector>>,
    // Active opt-in incremental Silero VAD worker for normal batch capture (#1276)
    streaming_vad: Option<crate::vad::StreamingVadSession>,
    // Meeting mode daemon (optional, created when meeting starts)
    /// The running meeting, its chunks processed on the worker's thread
    meeting_daemon: Option<MeetingWorker>,
    /// A meeting the previous daemon crashed during, to carry on once the
    /// event loop is ready; taken by `start_meeting`
    meeting_resume: Option<meeting::live::ResumePlan>,
    /// The running meeting's untranscribed audio, mirrored for a restart:
    /// what is buffered here and what the worker has not finished yet
    meeting_spool: Option<meeting::spool::Spool>,
    // Meeting state file path
    meeting_state_file_path: Option<PathBuf>,
    // Audio capture for meeting mode (dual: mic + loopback)
    meeting_audio_capture: Option<audio::DualCapture>,
    /// A running `voxtype meeting soundcheck`.
    meeting_soundcheck: Option<Soundcheck>,
    /// The meeting.sock level publisher and its "recording, not paused" flag.
    meeting_levels: Option<(
        tokio::task::JoinHandle<()>,
        Arc<std::sync::atomic::AtomicBool>,
    )>,
    // Chunk buffers for meeting mode (separate mic and loopback)
    meeting_mic_buffer: Vec<f32>,
    meeting_loopback_buffer: Vec<f32>,
    // Meeting event receiver
    meeting_event_rx: Option<meeting::MeetingEventReceiver>,
    // The recording announcement's progress, while it runs
    meeting_announce_rx: Option<tokio::sync::mpsc::Receiver<meeting::announce::Update>>,
    meeting_announce_task: Option<tokio::task::JoinHandle<meeting::announce::Status>>,
    // When the meeting's capture started: zero on its transcript timeline
    meeting_capture_started: Option<std::time::Instant>,
    // Missing-model notices already shown this run, so each pops up once
    meeting_notices_shown: std::collections::HashSet<String>,
    // Whether this meeting's first transcription error was already notified
    meeting_error_notified: bool,
    // GTCRN speech enhancer for mic echo cancellation
    speech_enhancer: Option<std::sync::Arc<audio::enhance::GtcrnEnhancer>>,
    // Whether the running meeting's mic goes through GTCRN. The enhancer
    // stays loaded between meetings; a meeting on the echo canceller skips it.
    meeting_gtcrn: bool,
    // PipeWire's echo canceller, while a meeting on speakers runs
    meeting_echo_canceller: Option<audio::echo_cancel::EchoCanceller>,
    // Watches the first seconds of the cancelled mic for a canceller that
    // delivers nothing; set while that is still open
    meeting_aec_liveness: Option<audio::echo_cancel::LivenessCheck>,
    // Media players that were paused when recording started (for resume on stop)
    paused_media_players: Vec<String>,
    // Audio streams that were ducked when recording started (for restore on recording stop)
    ducked_media_streams: Vec<audio::media::DuckedMediaStream>,
    // In-flight media volume fade, down at recording start or up at stop. Held
    // so the next duck/restore can serialize against it; see
    // `duck_media_streams` for why capturing originals mid-fade is unsafe.
    media_fade_task: Option<tokio::task::JoinHandle<()>>,
    // Set when `max_duration_secs` ends the session in flight, so the
    // outcome published for the OSD can say the limit stopped it.
    osd_limit_reached: bool,
    osd_session_started_at_ms: u64,
    osd_session_suppressed: std::sync::atomic::AtomicBool,
    /// True while the current recording suppresses audio feedback via
    /// `voxtype record start|toggle --no-feedback` (#1141).
    feedback_session_suppressed: std::sync::atomic::AtomicBool,
    /// When the daemon last went idle after being busy, as a trigger stamp
    /// (nanoseconds since the epoch; 0 while it has been idle since
    /// startup). A start request issued before this was issued while the
    /// daemon was busy, so it is ignored like one handled while busy
    /// (#1004). Without it, a `record toggle` sent during output waits in
    /// the signal queue and starts a recording once output finishes.
    idle_since: std::sync::atomic::AtomicU64,
    /// Whether the last state written was idle, so a repeated idle write
    /// does not move `idle_since` forward.
    last_state_idle: std::sync::atomic::AtomicBool,
    // Whether this session's outcome has been published. The first one
    // wins: some paths report a specific outcome (no speech) and then
    // fall through a generic one (empty result) on the way to idle.
    osd_outcome_sent: std::sync::atomic::AtomicBool,
    // An accepted model upgrade still waiting for its first successful
    // transcription, after which `setup migrate --cleanup` may delete the
    // previous model. Read once at startup so the hot path does no I/O.
    model_upgrade_pending: bool,
    // Dictation history (#209): settings, paths, and the dictation in
    // flight. Filled in as the session goes, written once it is back to
    // idle, so recording it never delays output.
    history: Arc<std::sync::Mutex<crate::history::recorder::Recorder>>,
    dictation: std::sync::Mutex<Option<crate::history::recorder::Pending>>,
    history_maintenance: Option<tokio::task::JoinHandle<()>>,
}

impl Daemon {
    /// Create a new daemon with the given configuration
    /// Send the last dictation again, for the paste-last key. This runs
    /// `voxtype paste-last`, the command a compositor binding runs: one code
    /// path for both kinds of hotkey, including its notification when
    /// history is off or empty.
    fn paste_last_dictation(&self) {
        let Ok(exe) = std::env::current_exe() else {
            tracing::warn!("Could not find the voxtype binary to paste the last dictation");
            return;
        };
        let mut command = tokio::process::Command::new(exe);
        if let Some(path) = &self.config_path {
            command.arg("--config").arg(path);
        }
        command
            .arg("paste-last")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        match command.spawn() {
            Ok(mut child) => {
                tokio::spawn(async move {
                    match child.wait().await {
                        Ok(status) if !status.success() => {
                            tracing::warn!("Pasting the last dictation failed ({status})")
                        }
                        Err(e) => tracing::warn!("Pasting the last dictation failed: {e}"),
                        _ => {}
                    }
                });
            }
            Err(e) => tracing::warn!("Could not paste the last dictation: {e}"),
        }
    }

    pub fn new(config: Config, config_path: Option<PathBuf>) -> Self {
        let state_file_path = config.resolve_state_file();
        let history = Arc::new(std::sync::Mutex::new(
            crate::history::recorder::Recorder::new(&config, config_path.clone()),
        ));

        // Initialize audio feedback if enabled
        let audio_feedback = if config.audio.feedback.enabled {
            match AudioFeedback::new(&config.audio.feedback) {
                Ok(feedback) => {
                    tracing::info!(
                        "Audio feedback enabled (theme: {}, volume: {:.0}%)",
                        config.audio.feedback.theme,
                        config.audio.feedback.volume * 100.0
                    );
                    Some(feedback)
                }
                Err(e) => {
                    tracing::warn!("Failed to initialize audio feedback: {}", e);
                    None
                }
            }
        } else {
            None
        };

        // Initialize text processor
        // Pass the language of the text so filler filtering can skip words
        // that are ordinary vocabulary there rather than disfluencies (#566)
        // and English-only cleanup runs only on English (#696).
        let text_processor =
            TextProcessor::new_for_config(&config.text, config.text_language(), &config);
        let vocabularies = Vocabularies::load(&config);
        if config.text.spoken_punctuation {
            tracing::info!("Spoken punctuation enabled");
        }
        if !config.text.replacements.is_empty() {
            tracing::info!(
                "Word replacements configured: {} rules",
                config.text.replacements.len()
            );
        }

        if config.streaming_active() && !output::supports_streaming(&config.output) {
            tracing::warn!(
                "Streaming is enabled, but the configured input-method output driver \
                 (fcitx5 / wl-ime-type) can't stream. Dictation runs in batch mode: \
                 text is committed when you finish."
            );
        }

        if config.streaming_active()
            && output::supports_streaming(&config.output)
            && config.output.active_post_process().is_some()
        {
            // [text] rules no longer belong in this warning: since the #669
            // fix they are applied when a streaming segment is committed, and
            // warning that a working setting is ignored is worse than not
            // warning at all. The LLM post_process hook is the one completed-
            // transcript stage streaming still skips (see the note in
            // output::streaming): incremental output would re-run it per
            // segment and let it rewrite already-typed text. Buffered output
            // runs it once, on the whole transcript.
            tracing::warn!(
                "Streaming is enabled, so output.post_process will NOT run. \
                 The post-process command needs a completed transcript, which \
                 streaming that types as you speak never produces. Set \
                 [output] streaming_commit = \"on_stop\", or disable streaming, \
                 to use it."
            );
        }
        if config.on_demand_loading() && config.streaming_requested() {
            // Streaming needs the transcriber loaded at startup:
            // try_start_streaming only uses the preloaded one.
            tracing::warn!(
                "Streaming is enabled, but on_demand_loading = true loads the model \
                 for each recording, so every dictation is transcribed after it ends. \
                 Set on_demand_loading = false for the active engine to stream."
            );
        }

        // Build the post-processor whenever configured (even when globally
        // disabled) so a single recording can opt back in with `--post-process`
        // (#924). Execution is gated on `post_process_enabled` and per-recording
        // overrides in `run_post_processing`.
        let post_processor = config.output.configured_post_process().map(|cfg| {
            if config.output.post_process_enabled {
                match cfg.llm() {
                    Some(llm) => tracing::warn!(
                        "Post-processing enabled through the {} model backend, timeout={}ms. {}",
                        llm.provider.as_str(),
                        cfg.timeout_ms,
                        crate::output::post_process::LATENCY_WARNING
                    ),
                    None => tracing::info!(
                        "Post-processing enabled: command={:?}, timeout={}ms",
                        cfg.command,
                        cfg.timeout_ms
                    ),
                }
            } else {
                tracing::info!(
                    "Post-processing is configured but disabled ([output] post_process_enabled = false)"
                );
            }
            PostProcessor::new(cfg)
        });

        // Initialize Voice Activity Detection if enabled
        let vad = match crate::vad::create_vad(&config) {
            Ok(Some(init)) => {
                tracing::info!(
                    "Voice Activity Detection enabled (backend: {:?}, configured: {:?}, threshold: {:.2}, min_speech: {}ms)",
                    init.backend,
                    config.vad.backend,
                    config.vad.threshold,
                    config.vad.min_speech_duration_ms
                );
                Some(Arc::from(init.detector))
            }
            Ok(None) => None,
            Err(e) => {
                // Without VAD, silence reaches the model and can be typed as
                // hallucinated text, so the user has to hear about it.
                let (title, body) = crate::vad::unavailable_notice(&config.vad, &e);
                tracing::warn!("Failed to initialize VAD, continuing without: {}", e);
                crate::notification::send_sync(title, &body);
                None
            }
        };

        // Meeting state file path (separate from push-to-talk state)
        let meeting_state_file_path = if state_file_path.is_some() {
            Some(Config::runtime_dir().join("meeting_state"))
        } else {
            None
        };

        let model_upgrade_pending = crate::model_upgrade::pending_first_success(
            &crate::model_upgrade::state_path(),
            config.model_name(),
        );
        let recording_engine = config.engine.to_string();

        Self {
            start_request: None,
            config,
            setups: setups::Setups::default(),
            first_run: first_run::FirstRun::default(),
            config_path,
            state_file_path,
            pid_file_path: None,
            audio_feedback,
            text_processor,
            session_text_is_english: true,
            vocabularies,
            recording_profile: None,
            recording_language: None,
            recording_post_process: None,
            post_processor,
            last_dictation: None,
            level_hub: None,
            meeting_event_hub: None,
            meeting_hud: meeting::MeetingHudState::idle(),
            level_emitter_task: None,
            silence_tracker: None,
            dead_input_rx: None,
            is_external_trigger: false,
            pinned_start_window: None,
            streaming_drain_pump: None,
            streaming_preview: None,
            idle_stop: None,
            streaming_recovery_audio: Vec::new(),
            streaming_pre_roll_samples: 0,
            warm_capture: None,
            current_take_pre_roll_samples: 0,
            transcribing_pre_roll_samples: 0,
            transcribing_model_override: None,
            cancelled_take: cancel_recovery::CancelledTakeBuffer::new(),
            pending_output_overrides: None,
            recovering_cancelled_take: false,
            #[cfg(test)]
            test_focused_app: None,
            streaming_stop_deadline: None,
            streaming_recovery_file_output_path: None,
            disowned_streaming_chain: None,
            streaming_stopped_at: None,

            osd_supervisor_task: None,
            #[cfg(target_os = "linux")]
            tray: None,
            pending_language: None,
            model_manager: None,
            capture_notices: Default::default(),
            model_notices: Default::default(),
            model_failed_at_startup: false,
            gpu_quarantined_at_start: false,
            model_load_task: None,
            model_load_target: None,
            last_activity_at: Instant::now(),
            model_load_error: None,
            override_cache: None,
            override_load_task: None,
            whisper_prepare_task: None,
            transcription_task: None,
            standby_capture: None,
            deferred_output: None,
            hotkey_down: false,
            active_transcriber: None,
            #[cfg(test)]
            history_test_capture: None,
            #[cfg(test)]
            history_test_output_chain: None,
            #[cfg(test)]
            history_test_streaming_chain: None,
            #[cfg(test)]
            history_test_eager_loop: None,
            #[cfg(test)]
            history_test_next_capture: None,
            #[cfg(test)]
            history_test_completion_observer: None,
            #[cfg(test)]
            test_hotkey_events: None,
            recording_engine,
            transcriber_preloaded: None,
            gpu_unavailable: None,
            dictation_timing: None,
            whisper_bridge: std::sync::atomic::AtomicU8::new(0),
            eager_chunk_tasks: Vec::new(),
            eager_decoded: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            vad,
            streaming_vad: None,
            meeting_daemon: None,
            meeting_resume: None,
            meeting_spool: None,
            meeting_state_file_path,
            meeting_audio_capture: None,
            meeting_levels: None,
            meeting_soundcheck: None,
            meeting_mic_buffer: Vec::new(),
            meeting_loopback_buffer: Vec::new(),
            meeting_event_rx: None,
            meeting_announce_rx: None,
            meeting_announce_task: None,
            meeting_capture_started: None,
            meeting_notices_shown: std::collections::HashSet::new(),
            meeting_error_notified: false,
            speech_enhancer: None,
            meeting_gtcrn: false,
            meeting_echo_canceller: None,
            meeting_aec_liveness: None,
            paused_media_players: Vec::new(),
            ducked_media_streams: Vec::new(),
            media_fade_task: None,
            osd_limit_reached: false,
            osd_session_started_at_ms: 0,
            osd_session_suppressed: std::sync::atomic::AtomicBool::new(false),
            feedback_session_suppressed: std::sync::atomic::AtomicBool::new(false),
            idle_since: std::sync::atomic::AtomicU64::new(0),
            last_state_idle: std::sync::atomic::AtomicBool::new(true),
            osd_outcome_sent: std::sync::atomic::AtomicBool::new(false),
            model_upgrade_pending,
            history,
            dictation: std::sync::Mutex::new(None),
            history_maintenance: None,
        }
    }

    /// Add to the dictation in flight, when history is recording it.
    fn history_note(&self, note: impl FnOnce(&mut crate::history::recorder::Pending)) {
        if let Some(pending) = self
            .dictation
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
        {
            note(pending);
        }
    }

    /// Start recording a dictation to history, if it is on and not paused.
    fn history_context(&self) -> Option<crate::history::recorder::DeliveryContext> {
        self.dictation
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
            .map(|pending| pending.delivery_context())
    }

    /// Copy facts reported by the engine selected for this recording.
    fn history_transcriber_metadata(&self, engine: &dyn Transcriber) {
        let metadata = engine.runtime_metadata();
        let language = engine.last_detected_language();
        self.history_note(|pending| {
            if let Some(model) = metadata.model {
                pending.entry.model = model;
            }
            pending.entry.backend = metadata.backend;
            pending.entry.model_load_ms = metadata.model_load_ms;
            if language.is_some() {
                pending.entry.language = language;
            }
        });
    }

    /// Start recording a dictation to history, if it is on and not paused.
    fn history_eager_transcriber_metadata(&self, engine: &dyn Transcriber) {
        if self
            .eager_decoded
            .load(std::sync::atomic::Ordering::Acquire)
        {
            self.history_transcriber_metadata(engine);
        } else {
            let loaded = engine.runtime_metadata();
            self.history_note(|pending| {
                if let Some(model) = loaded.model {
                    pending.entry.model = model;
                }
                pending.entry.model_load_ms = loaded.model_load_ms;
                pending.entry.backend = None;
                pending.entry.language = None;
            });
        }
    }

    fn history_begin(&self, state: &State) {
        use crate::history::Trigger;
        let pending = self
            .history
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .begin();
        let pending = pending.map(|mut p| {
            let model_override = match state {
                State::Recording { model_override, .. }
                | State::EagerRecording { model_override, .. }
                | State::Streaming { model_override, .. } => model_override.as_deref(),
                _ => None,
            };
            let (engine, model) = self.recording_engine_and_model(model_override);
            p.entry.engine = engine;
            p.entry.model = model;
            p.entry.language = match &self.recording_language {
                Some(language) if !state.is_streaming() => {
                    language.config.active_language().map(str::to_string)
                }
                _ => self.config.active_language().map(str::to_string),
            };
            p.entry.streaming = state.is_streaming();
            p.entry.trigger = if self.is_external_trigger {
                Trigger::Record
            } else {
                Trigger::Hotkey
            };
            let device = self.config.audio.device.trim();
            p.entry.input_device = (!device.is_empty()).then(|| device.to_string());
            let (variant, _) = crate::history::recorder::binary_variant_and_backend();
            p.entry.variant = variant;
            p
        });
        *self.dictation.lock().unwrap_or_else(|e| e.into_inner()) = pending;
    }

    /// The dictation is over: write it in the background.
    fn history_commit(&self) {
        if let Some(pending) = self.history_take() {
            self.history_commit_pending(pending);
        }
    }

    /// Take the dictation's history entry out of the recorder, for a
    /// dictation whose text is delivered after the next one starts.
    fn history_take(&self) -> Option<crate::history::recorder::Pending> {
        let mut pending = self
            .dictation
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()?;
        if self.osd_limit_reached && pending.entry.ended_by == crate::history::EndedBy::Released {
            pending.entry.ended_by = crate::history::EndedBy::Timeout;
        }
        Some(pending)
    }

    fn history_swap(
        &self,
        pending: Option<crate::history::recorder::Pending>,
    ) -> Option<crate::history::recorder::Pending> {
        std::mem::replace(
            &mut *self.dictation.lock().unwrap_or_else(|e| e.into_inner()),
            pending,
        )
    }

    fn history_commit_pending(&self, pending: crate::history::recorder::Pending) {
        let _ = self
            .history
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .commit(pending);
    }

    /// Play audio feedback sound if enabled and not suppressed for this recording
    fn play_feedback(&self, event: SoundEvent) {
        if self
            .feedback_session_suppressed
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            return;
        }
        if let Some(ref feedback) = self.audio_feedback {
            feedback.play(event);
        }
    }

    /// Pause MPRIS media players if configured, storing which ones were paused
    async fn pause_media_players(&mut self) {
        if self.config.audio.pause_media {
            self.paused_media_players =
                audio::media::pause_playing_players(&self.config.audio.pause_media_ignored_players)
                    .await;
        }
    }

    /// Duck active audio streams if configured, storing original volumes
    async fn duck_media_streams(&mut self) {
        if self.config.audio.duck_media {
            // Wait out any restore still fading up. Its final write is what
            // puts the streams back at their true original volumes, and
            // enumerating before that lands would capture intermediate values
            // as the new originals — every fast toggle cycle would then store
            // a quieter baseline and media would drift down permanently.
            // Normally already finished, so this costs nothing.
            if let Some(task) = self.media_fade_task.take() {
                let _ = task.await;
            }
            // Streams of the players just paused are left alone: they go
            // quiet by themselves, and a player that re-creates its stream on
            // resume would otherwise inherit the ducked level.
            let paused_apps = audio::media::player_apps(&self.paused_media_players).await;
            let (streams, fade) = audio::media::duck_playing_audio(
                self.config.audio.duck_media_volume_percent,
                self.config.audio.duck_media_fade_ms,
                &paused_apps,
            )
            .await;
            self.ducked_media_streams = streams;
            self.media_fade_task = fade;
        }
    }

    /// Restore any audio streams that were ducked at recording start
    fn restore_ducked_media_streams(&mut self) {
        if !self.ducked_media_streams.is_empty() {
            // Abort rather than await a fade still on its way down: this path
            // is synchronous, and the restore we are about to spawn ends by
            // writing the stored originals, so an interrupted duck ramp is
            // corrected either way.
            if let Some(task) = self.media_fade_task.take() {
                task.abort();
            }
            let streams = std::mem::take(&mut self.ducked_media_streams);
            self.media_fade_task = Some(tokio::spawn(audio::media::restore_ducked_audio(
                streams,
                self.config.audio.duck_media_volume_percent,
                self.config.audio.duck_media_fade_ms,
            )));
        }
    }

    /// Resume any MPRIS media players that were paused at recording start
    fn resume_media_players(&mut self) {
        if !self.paused_media_players.is_empty() {
            let players = std::mem::take(&mut self.paused_media_players);
            tokio::spawn(audio::media::resume_players(players));
        }
    }

    /// Suppress media before opening the microphone so playback cannot leak
    /// into the beginning of a recording.
    async fn suppress_recording_media(&mut self) {
        self.pause_media_players().await;
        self.duck_media_streams().await;
    }

    /// Restore media as soon as microphone capture has stopped. Transcription
    /// and text output may continue after this point without keeping playback
    /// paused or ducked.
    fn restore_recording_media(&mut self) {
        self.restore_ducked_media_streams();
        self.resume_media_players();
    }

    /// Leave the failure visible until the next recording/state change, without
    /// changing the public state-file protocol or requiring audio feedback.
    fn queue_language(&mut self, language: &str) -> std::result::Result<(), String> {
        let path = self
            .config_path
            .clone()
            .or_else(Config::resolve_existing_path)
            .ok_or("No configuration file is available")?;
        self.pending_language = Some(crate::language_selection::persist(
            &self.config,
            &path,
            language,
        )?);
        Ok(())
    }

    fn apply_pending_language(&mut self, idle: bool) -> bool {
        if !idle {
            return false;
        }
        let Some(next) = self.pending_language.take() else {
            return false;
        };
        // No active capture/transcription is touched. All future construction,
        // including resident workers and per-record overrides, uses this snapshot.
        if let Some(task) = self.model_load_task.take() {
            task.abort();
        }
        if let Some((_, task)) = self.override_load_task.take() {
            task.abort();
        }
        if let Some(task) = self.whisper_prepare_task.take() {
            task.abort();
        }
        self.transcriber_preloaded = None;
        self.override_cache = None;
        self.config = next;
        self.model_manager = (self.config.engine == crate::config::TranscriptionEngine::Whisper)
            .then(|| ModelManager::for_config(&self.config, self.config_path.clone()));
        self.text_processor = TextProcessor::new_for_config(
            &self.config.text,
            self.config.text_language(),
            &self.config,
        );
        self.reset_setups();
        tracing::info!(language = ?self.config.active_language(), "Tray language applied for next dictation");
        true
    }

    fn show_tray_error(&self) {
        #[cfg(target_os = "linux")]
        if let Some(tray) = &self.tray {
            tray.update(crate::tray::TrayState::Error);
        }
    }

    /// Update the state file if configured
    fn update_state(&self, state_name: &str) {
        self.note_idle_transition(state_name);
        #[cfg(target_os = "linux")]
        if let Some(tray) = &self.tray {
            tray.update(tray_state_for(state_name, self.model_failed_at_startup));
        }
        if let Some(ref path) = self.state_file_path {
            write_state_file(path, state_name);
        }

        // OSD suppression marker lifecycle. Consuming the sentinel here rather
        // than at output time is deliberate: the OSD appears when recording
        // starts, so the decision has to be made before the surface is drawn.
        // The marker survives the transcribing state and is cleared on the way
        // back to idle.
        match state_name {
            "recording" | "streaming" => {
                let suppressed = read_bool_override("no_osd").unwrap_or(false);
                self.osd_session_suppressed
                    .store(suppressed, std::sync::atomic::Ordering::Relaxed);
                set_osd_suppressed(suppressed);
                if let Some(feedback_suppressed) = read_bool_override("no_feedback") {
                    self.feedback_session_suppressed
                        .store(feedback_suppressed, std::sync::atomic::Ordering::Relaxed);
                }
            }
            "idle" | "stopped" => {
                #[cfg(target_os = "linux")]
                crate::output::modifier_guard::discard_prefetched();
                if let Some(path) = self.config.output.resolve_streaming_preview_file() {
                    crate::output::preview::clear_file(&path);
                }
                self.history_commit();
                self.feedback_session_suppressed
                    .store(false, std::sync::atomic::Ordering::Relaxed);
                set_osd_suppressed(false);
                if self.state_file_path.is_some() {
                    osd::session::clear_session(&Config::runtime_dir());
                }
            }
            _ => {}
        }
    }

    /// Resolve `[osd] frontend` (logging the choice and why, once) and
    /// start the OSD supervisor. Returns the active frontend's name for
    /// `voxtype status`, or "none" when nothing can run.
    fn spawn_osd(&mut self) -> &'static str {
        use osd::config::OsdFrontend;
        let configured = osd::frontend::effective_configured(self.config.osd.frontend);
        let resolution = osd::frontend::resolve(configured, &osd::frontend::SystemProbe);
        // Tell the user once per start when the OSD they asked for by name
        // won't be the one shown. The default `auto` never notifies, only
        // logs below. Respawns don't repeat it. Off the runtime threads,
        // since the notification is sent synchronously.
        if let Some((title, body)) = osd::frontend::fallback_notice(&resolution) {
            tokio::task::spawn_blocking(move || crate::notification::send_sync(&title, &body));
        }
        let Some(active) = resolution.active else {
            tracing::warn!(
                "OSD frontend: none ({}). Run `voxtype setup osd --status` for details, \
                 or set [osd] enabled = false.",
                resolution.reason
            );
            return "none";
        };
        tracing::info!("OSD frontend: {} ({})", active.as_str(), resolution.reason);
        // Explicit values keep the launcher's own resolution, unchanged.
        let forced = (configured == OsdFrontend::Auto).then_some(active);
        self.osd_supervisor_task = Some(osd::supervisor::spawn(forced));
        active.as_str()
    }

    /// Publish `recording.json` for the session `state` just started, so OSD
    /// frontends can show elapsed time, the remaining time before
    /// `max_duration_secs`, and which engine and model this recording uses.
    /// Skipped when the state file is disabled, like every runtime file the
    /// OSD reads.
    fn begin_osd_session(&mut self, state: &State) {
        self.active_transcriber = None;
        self.session_text_is_english = match (state, &self.recording_language) {
            // A recording in another language asks its own configuration.
            (State::Recording { .. } | State::EagerRecording { .. }, Some(language)) => {
                crate::setup::lard::is_english(language.config.text_language())
            }
            (
                State::Recording { model_override, .. }
                | State::EagerRecording { model_override, .. },
                None,
            ) => self.override_text_is_english(model_override.as_deref()),
            // Streaming always runs the configured model.
            _ => true,
        };
        self.eager_decoded = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.history_begin(state);
        self.osd_limit_reached = false;
        self.osd_outcome_sent
            .store(false, std::sync::atomic::Ordering::Relaxed);
        if self.state_file_path.is_none() {
            return;
        }
        let (mode, model_override) = match state {
            State::Recording { model_override, .. }
            | State::EagerRecording { model_override, .. } => ("recording", model_override),
            State::Streaming { model_override, .. } => ("streaming", model_override),
            _ => return,
        };
        let (engine, model) = self.recording_engine_and_model(model_override.as_deref());
        self.osd_session_started_at_ms = osd::session::now_unix_ms();
        osd::session::write_session(
            &Config::runtime_dir(),
            &osd::session::OsdSession {
                mode: mode.to_string(),
                started_at_ms: self.osd_session_started_at_ms,
                max_duration_secs: u64::from(self.config.audio.max_duration_secs),
                engine,
                model,
                audio_device: self.config.audio.device.clone(),
            },
        );
    }

    /// Whether English-only cleanup may run on a recording made with
    /// `model_override`.
    ///
    /// The text processor is built for the configured engine and model. A
    /// `--model` override swaps in another model, even another engine, for
    /// one recording, and what made the configured one English (an
    /// English-only model, most of all) may not hold for it. So the same
    /// rule is asked of the configuration that recording runs with. Without
    /// an override the processor's own language gate is the answer.
    fn override_text_is_english(&self, model_override: Option<&str>) -> bool {
        let Some(name) = model_override else {
            return true;
        };
        match model_catalog::override_route(&self.config, name) {
            Ok(route) => model_catalog::override_text_is_english(&self.config, name, &route),
            // Refused before it records anything.
            Err(_) => true,
        }
    }

    /// The engine and model that will serve a recording, after any
    /// per-recording `--model` override.
    fn recording_engine_and_model(&self, model_override: Option<&str>) -> (String, String) {
        let engine = self.config.engine.to_string();
        let Some(name) = model_override else {
            return (engine, self.config.model_name().to_string());
        };
        match crate::model_catalog::override_route(&self.config, name) {
            Ok(crate::model_catalog::OverrideRoute::Separate { engine, model }) => {
                (engine.to_string(), model)
            }
            _ => (engine, name.to_string()),
        }
    }

    /// Publish the outcome of a session that delivered `text`.
    fn publish_osd_text_outcome(&self, text: &str) {
        let chars = text.chars().count();
        let kind = if chars == 0 {
            osd::session::OutcomeKind::Empty
        } else {
            osd::session::OutcomeKind::Ok
        };
        self.publish_osd_outcome(kind, chars);
    }

    /// Publish `outcome.json` saying how the session just ended, for OSD
    /// frontends to confirm the result.
    fn publish_osd_outcome(&self, outcome: osd::session::OutcomeKind, chars: usize) {
        {
            use crate::history::Outcome;
            use osd::session::OutcomeKind;
            let decided = match outcome {
                OutcomeKind::Ok
                | OutcomeKind::CopiedNoTextField
                | OutcomeKind::CopiedPasswordField
                | OutcomeKind::CopiedWindowChanged => Outcome::Delivered,
                OutcomeKind::NoSpeech => Outcome::NoSpeech,
                OutcomeKind::TooShort => Outcome::TooShort,
                OutcomeKind::Empty => Outcome::Empty,
                OutcomeKind::Cancelled => Outcome::Cancelled,
                // A silent microphone is the history's "heard no speech",
                // seen before transcription instead of after it.
                OutcomeKind::NoInput => Outcome::NoSpeech,
                OutcomeKind::Error => Outcome::TranscriptionFailed,
                OutcomeKind::OutputFailed => Outcome::OutputFailed,
            };
            self.history_note(|p| p.outcome(decided, None));
        }
        if self.state_file_path.is_none()
            || self
                .osd_outcome_sent
                .swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            return;
        }
        osd::session::write_outcome(
            &Config::runtime_dir(),
            &osd::session::OsdOutcome {
                outcome,
                session_started_at_ms: self.osd_session_started_at_ms,
                suppressed: self
                    .osd_session_suppressed
                    .load(std::sync::atomic::Ordering::Relaxed),
                chars,
                limit_reached: self.osd_limit_reached,
                at_ms: osd::session::now_unix_ms(),
            },
        );
    }

    /// Build a `SpeechTracker` for silence-based auto-stop, if `armed` and
    /// the feature is configured. `armed` should be `true` only for
    /// external-trigger (wake-word) sessions — see the doc comment on
    /// `silence_tracker` — never for hotkey-driven push-to-talk/toggle
    /// recordings, which already have an explicit user-driven stop.
    fn new_speech_tracker(&self, armed: bool) -> Option<audio::levels::SpeechTracker> {
        if !armed {
            return None;
        }
        self.config
            .audio
            .external_trigger_silence_timeout_secs
            .map(|timeout| {
                tracing::info!(
                    "Silence auto-stop armed for this session (timeout={:.1}s, threshold={:.1}dBFS)",
                    timeout,
                    self.config.audio.external_trigger_speech_threshold_dbfs,
                );
                audio::levels::SpeechTracker::new(
                    self.config.audio.external_trigger_speech_threshold_dbfs,
                )
            })
    }

    /// Arm the dead-input guard for the capture about to start.
    fn start_dead_input_guard(&mut self) -> Option<audio::input_guard::DeadInputGuard> {
        self.dead_input_rx = None;
        if !self.config.audio.dead_input.enabled {
            return None;
        }

        let (guard, report_rx) = audio::input_guard::DeadInputGuard::new(
            self.config.audio.sample_rate,
            &self.config.audio.dead_input,
        );
        self.dead_input_rx = Some(report_rx);
        Some(guard)
    }

    fn disarm_dead_input_guard(&mut self) {
        self.dead_input_rx = None;
    }

    /// Whether the current batch capture should run incremental Silero VAD (#1276).
    fn should_use_streaming_vad(&self) -> bool {
        self.config.vad.enabled
            && self.config.vad.streaming_check
            && !self.config.eager_enabled()
            && self.vad.is_some()
    }

    /// Hold the "listening" cues until the device delivers real samples
    /// (see [`audio::wait_for_signal`]). Returns the chunk that proved the
    /// device warm, which the caller must hand to the chunk pump.
    ///
    /// On cold starts, emits a PipeWire idle-suspension warning (#817) if
    /// reaching the first live audio frame took longer than 200 ms.
    async fn await_device_warmup(
        &self,
        chunk_rx: &mut tokio::sync::mpsc::Receiver<Vec<f32>>,
        capture_started: Instant,
    ) -> Option<Vec<f32>> {
        if !self.config.audio.wait_for_device {
            if let Some(warning) = audio::pre_roll::cold_start_wakeup_warning(
                capture_started.elapsed(),
                self.config.audio.effective_warm_mic_secs(),
            ) {
                tracing::warn!("{warning}");
            }
            return None;
        }
        let chunk = audio::wait_for_signal(chunk_rx, DEVICE_WARMUP_TIMEOUT).await;
        if chunk.is_some() {
            if let Some(warning) = audio::pre_roll::cold_start_wakeup_warning(
                capture_started.elapsed(),
                self.config.audio.effective_warm_mic_secs(),
            ) {
                tracing::warn!("{warning}");
            }
        }
        chunk
    }

    /// Expiry deadline for the parked warm microphone stream, if one is open.
    fn warm_capture_deadline(&self) -> Option<tokio::time::Instant> {
        self.warm_capture.as_ref().map(|w| w.expires_at)
    }

    /// Close any warm microphone stream cleanly (#1191).
    async fn teardown_warm_capture(&mut self, reason: &str) {
        if let Some(mut warm) = self.warm_capture.take() {
            tracing::debug!(reason, device = %warm.device, "Closing warm microphone stream");
            let _ = warm.capture.stop().await;
        }
    }

    /// If `config.toml` changed while idle and altered the configured audio
    /// device, sample rate, or disabled `warm_mic_secs`, tear down any open
    /// warm capture stream immediately (#1191).
    async fn check_warm_capture_config_changed(&mut self, idle: bool) {
        if !idle || self.warm_capture.is_none() {
            return;
        }
        let Some(path) = self.config_path.as_deref() else {
            return;
        };
        let Ok(file) = crate::config::load_config(Some(path)) else {
            return;
        };
        let changed = self.warm_capture.as_ref().is_some_and(|warm| {
            file.audio.effective_warm_mic_secs() == 0
                || file.audio.device != warm.device
                || file.audio.sample_rate != warm.sample_rate
        });
        if changed {
            self.teardown_warm_capture("audio config changed on disk")
                .await;
        }
    }

    /// Attempt to reuse the parked warm capture stream for a new take with
    /// zero PipeWire wake-up gap (#1191). Returns `None` on cold starts, after
    /// expiry, on device/sample-rate change, or if the warm stream died.
    async fn try_take_warm_capture(
        &mut self,
        retention: audio::CaptureRetention,
    ) -> Option<(Box<dyn AudioCapture>, audio::WarmResume)> {
        let mut warm = self.warm_capture.take()?;
        let warm_secs = self.config.audio.effective_warm_mic_secs();
        if !warm.is_reusable_at(
            &self.config.audio.device,
            self.config.audio.sample_rate,
            warm_secs,
            tokio::time::Instant::now(),
        ) {
            tracing::debug!(
                warm_device = %warm.device,
                configured_device = %self.config.audio.device,
                "Warm microphone stream no longer valid; closing before cold start"
            );
            let _ = warm.capture.stop().await;
            return None;
        }
        match warm.capture.resume_warm(retention).await {
            Ok(resumed) => {
                tracing::debug!(
                    pre_roll_samples = resumed.pre_roll.len(),
                    device = %warm.device,
                    "Reusing warm microphone stream"
                );
                Some((warm.capture, resumed))
            }
            Err(error) => {
                tracing::warn!(
                    "Warm microphone stream unavailable ({error}); opening fresh capture"
                );
                let _ = warm.capture.stop().await;
                None
            }
        }
    }

    /// End a take's capture, keeping the stream warm for `warm_mic_secs` when
    /// enabled and `allow_warm` is true (normal stop or clean cancel), or
    /// stopping it outright otherwise (#1191).
    async fn finish_capture(
        &mut self,
        mut capture: Box<dyn AudioCapture>,
        allow_warm: bool,
    ) -> std::result::Result<Vec<f32>, crate::error::AudioError> {
        let warm_secs = self.config.audio.effective_warm_mic_secs();
        if allow_warm && warm_secs > 0 && self.meeting_daemon.is_none() {
            self.teardown_warm_capture("replacing prior warm stream")
                .await;
            let pre_roll_ms = self.config.audio.effective_pre_roll_ms();
            let (samples, kept_warm) = capture.park_warm(pre_roll_ms).await?;
            if kept_warm {
                self.warm_capture = Some(audio::pre_roll::WarmCapture {
                    capture,
                    device: self.config.audio.device.clone(),
                    sample_rate: self.config.audio.sample_rate,
                    expires_at: tokio::time::Instant::now() + Duration::from_secs(warm_secs),
                });
            }
            Ok(samples)
        } else {
            capture.stop().await
        }
    }

    /// Like [`Self::await_device_warmup`], also collecting any leading
    /// all-zero chunks skipped during warm-up so incremental VAD observes the
    /// exact prefix stored in the capture buffer.
    async fn await_device_warmup_with_skipped(
        &self,
        chunk_rx: &mut tokio::sync::mpsc::Receiver<Vec<f32>>,
        capture_started: Instant,
    ) -> (Option<Vec<f32>>, Vec<Vec<f32>>) {
        if !self.config.audio.wait_for_device {
            if let Some(warning) = audio::pre_roll::cold_start_wakeup_warning(
                capture_started.elapsed(),
                self.config.audio.effective_warm_mic_secs(),
            ) {
                tracing::warn!("{warning}");
            }
            return (None, Vec::new());
        }
        let (chunk, skipped) =
            audio::wait_for_signal_with_skipped(chunk_rx, DEVICE_WARMUP_TIMEOUT).await;
        if chunk.is_some() {
            if let Some(warning) = audio::pre_roll::cold_start_wakeup_warning(
                capture_started.elapsed(),
                self.config.audio.effective_warm_mic_secs(),
            ) {
                tracing::warn!("{warning}");
            }
        }
        (chunk, skipped)
    }

    /// Start a batch (non-streaming) audio capture. `track_silence` arms
    /// silence-based auto-stop when the session is external-trigger and the
    /// feature is configured (see `new_speech_tracker`) — pass `false` for
    /// hotkey-driven recordings.
    async fn start_recording_capture(
        &mut self,
        track_silence: bool,
    ) -> std::result::Result<Box<dyn AudioCapture>, ()> {
        // A `record cancel` issued while idle leaves its trigger file behind,
        // and the idle-time sweep that was meant to consume it never runs:
        // its 500ms timer sits in a select! loop whose unconditional 100ms
        // poll arm recreates every timer each iteration, so the 500ms sleep
        // restarts forever. A stale trigger then kills this recording (and
        // each one after it) ~100-400ms in. Consume it here, at the single
        // point every recording path passes through, so a cancel can only
        // ever apply to a recording that was live, or already requested,
        // when it was issued (#606).
        discard_stale_cancel(self.start_request);
        discard_stale_skip_post_process(self.start_request);
        #[cfg(test)]
        let test_capture = self.history_test_capture.take();
        #[cfg(not(test))]
        let test_capture: Option<Box<dyn AudioCapture>> = None;

        if test_capture.is_none() {
            if let Some((capture, resumed)) = self
                .try_take_warm_capture(audio::CaptureRetention::Retain)
                .await
            {
                self.current_take_pre_roll_samples = resumed.pre_roll.len();
                self.is_external_trigger = track_silence;
                let speech_tracker = self.new_speech_tracker(track_silence);
                self.silence_tracker = speech_tracker.clone();
                let guard = self.start_dead_input_guard();
                let sink = self.level_hub.as_ref().map(|hub| hub.frame_sink());

                if let Some(handle) = self.level_emitter_task.take() {
                    handle.abort();
                }
                self.streaming_vad = None;
                let mut vad_tap = None;
                if self.should_use_streaming_vad() {
                    if let Some(mut session) = self
                        .vad
                        .as_ref()
                        .and_then(|vad| vad.start_streaming_session())
                    {
                        if let Some(tap) = session.take_tap() {
                            if !resumed.pre_roll.is_empty() {
                                tap.try_send(resumed.pre_roll);
                            }
                            vad_tap = Some(tap);
                            self.streaming_vad = Some(session);
                        }
                    }
                }
                if audio::levels::needs_chunk_pump(
                    sink.is_some(),
                    speech_tracker.is_some(),
                    guard.is_some(),
                    vad_tap.is_some(),
                ) {
                    self.level_emitter_task = Some(audio::levels::spawn_chunk_pump_with_vad_tap(
                        resumed.chunk_rx,
                        None,
                        sink,
                        None,
                        speech_tracker,
                        guard,
                        vad_tap,
                    ));
                }
                self.capture_notices.clear();
                return Ok(capture);
            }
        }

        self.current_take_pre_roll_samples = 0;
        let capture = match test_capture {
            Some(capture) => Ok(capture),
            None => audio::create_capture(&self.config.audio),
        };
        let capture_started = Instant::now();
        match capture {
            Ok(mut capture) => match capture.start().await {
                Ok(mut chunk_rx) => {
                    // Hold back the "listening" cues (start sound, OSD,
                    // notification, state change — all downstream of this
                    // return) until the device warms up. The transcript does
                    // not depend on the consumed chunks: CpalCapture
                    // accumulates every sample in its internal buffer
                    // independently of this channel. The warm chunk goes to
                    // the chunk pump below, so the OSD, the silence tracker
                    // and the dead-input guard see the first real samples.
                    let (warm_chunk, skipped_zero_chunks) = self
                        .await_device_warmup_with_skipped(&mut chunk_rx, capture_started)
                        .await;
                    self.is_external_trigger = track_silence;
                    let speech_tracker = self.new_speech_tracker(track_silence);
                    self.silence_tracker = speech_tracker.clone();
                    let guard = self.start_dead_input_guard();
                    let sink = self.level_hub.as_ref().map(|hub| hub.frame_sink());

                    // Cancel any prior emitter and incremental VAD session (defensive).
                    if let Some(handle) = self.level_emitter_task.take() {
                        handle.abort();
                    }
                    self.streaming_vad = None;
                    let mut vad_tap = None;
                    if self.should_use_streaming_vad() {
                        if let Some(mut session) = self
                            .vad
                            .as_ref()
                            .and_then(|vad| vad.start_streaming_session())
                        {
                            if let Some(tap) = session.take_tap() {
                                for zeros in skipped_zero_chunks {
                                    tap.try_send(zeros);
                                }
                                vad_tap = Some(tap);
                                self.streaming_vad = Some(session);
                            }
                        }
                    }

                    // With no consumer, chunk_rx is dropped, as it was before
                    // silence tracking and the dead-input guard existed.
                    if audio::levels::needs_chunk_pump(
                        sink.is_some(),
                        speech_tracker.is_some(),
                        guard.is_some(),
                        vad_tap.is_some(),
                    ) {
                        self.level_emitter_task =
                            Some(audio::levels::spawn_chunk_pump_with_vad_tap(
                                chunk_rx,
                                warm_chunk,
                                sink,
                                None,
                                speech_tracker,
                                guard,
                                vad_tap,
                            ));
                    }
                    self.capture_notices.clear();
                    Ok(capture)
                }
                Err(e) => {
                    tracing::error!("Failed to start audio: {}", e);
                    self.show_tray_error();
                    self.report_capture_failure(&e).await;
                    Err(())
                }
            },
            Err(e) => {
                tracing::error!("Failed to create audio capture: {}", e);
                self.show_tray_error();
                self.report_capture_failure(&e).await;
                Err(())
            }
        }
    }

    /// Stop the level emitter task (if running). The capture's chunk
    /// receiver will close when the capture itself is dropped, which would
    /// also end the emitter naturally — this just tightens the loop on
    /// state transitions.
    fn stop_level_emitter(&mut self) {
        if let Some(handle) = self.level_emitter_task.take() {
            handle.abort();
        }
    }

    /// File-mode delivery with the daemon's clipboard fallback. Tells the
    /// user when the transcript didn't land at the path they asked for.
    async fn deliver_file_output(&self, path: &Path, text: &str) -> FileDelivery {
        let cfg = &self.config.output;
        let fallback = if cfg.fallback_to_clipboard {
            let mut clipboard = cfg.clone();
            clipboard.mode = OutputMode::Clipboard;
            output::create_output_chain(&clipboard)
        } else {
            Vec::new()
        };
        let context = self.history_context();
        let delivery = deliver_to_file_observed(path, text, cfg, &fallback, context.as_ref()).await;
        match &delivery {
            FileDelivery::Written => {}
            FileDelivery::FellBack(err) => {
                notification::send(
                    "Voxtype",
                    &format!(
                        "Could not write {}: {}. Transcription copied to the clipboard instead.",
                        path.display(),
                        err
                    ),
                )
                .await
            }
            FileDelivery::Lost(err) => {
                notification::send(
                    "Voxtype",
                    &format!(
                        "Could not write {}: {}. The transcription was not saved.",
                        path.display(),
                        err
                    ),
                )
                .await
            }
        }
        delivery
    }

    /// Resolve the file-output target path for a recording, if any.
    ///
    /// Priority: 1. CLI `--file=path`, 2. CLI `--file` (config's
    /// `file_path`), 3. profile `output_mode = "file"`, 4. config
    /// `mode = "file"`. Shared by the classic (batch) transcription path
    /// and the streaming path so a `--file=` override behaves the same
    /// regardless of which one `[whisper] streaming` selects — before
    /// this was factored out, only the classic path consulted it, so a
    /// streaming session silently ignored `--file=` and typed at the
    /// cursor instead.
    fn resolve_file_output_path(
        &self,
        output_override: &Option<OutputOverride>,
        profile_output_mode: Option<OutputMode>,
    ) -> Option<PathBuf> {
        match output_override {
            // CLI --file=path.txt
            Some(OutputOverride::FileWithPath(path)) => Some(path.clone()),
            // CLI --file (no path) - use config's file_path
            Some(OutputOverride::Mode(OutputMode::File)) => self.config.output.file_path.clone(),
            // Profile specifies file mode
            None if profile_output_mode == Some(OutputMode::File) => {
                self.config.output.file_path.clone()
            }
            // Config mode = "file" (no CLI override)
            None if self.config.output.mode == OutputMode::File => {
                self.config.output.file_path.clone()
            }
            _ => None,
        }
    }

    /// Attempt to start a streaming transcription session.
    ///
    /// Returns `true` and populates the streaming locals on success. Returns
    /// `false` (and does nothing) when:
    /// - the preloaded transcriber is `None` (always with on_demand_loading:
    ///   nothing is preloaded, see `Config::streaming_enabled`);
    /// - the preloaded transcriber's `as_streaming()` returns `None`;
    /// - audio capture or `start_stream` fail.
    ///
    /// On `false`, callers should fall through to the existing batch
    /// recording path.
    #[allow(clippy::too_many_arguments)]
    async fn try_start_streaming(
        &mut self,
        state: &mut State,
        audio_capture: &mut Option<Box<dyn AudioCapture>>,
        streaming_handle: &mut Option<StreamHandle>,
        streaming_session: &mut Option<StreamingSession>,
        streaming_chain: &mut Option<Vec<Box<dyn TextOutput>>>,
        model_override: Option<String>,
        track_silence: bool,
    ) -> bool {
        // Same stale-trigger hazard as start_recording_capture: Streaming is
        // an is_recording() state, so a leftover cancel file would kill the
        // session moments after it starts. See #606.
        discard_stale_cancel(self.start_request);
        discard_stale_skip_post_process(self.start_request);
        // An override model, or an override language (#484), has its own
        // transcriber, which records in batch mode; streaming would run the
        // default model in the configured language instead.
        if self.recording_language.is_some() {
            return false;
        }
        if let Some(name) = model_override.as_deref() {
            let other_whisper = self.config.sentence_streaming().is_some()
                && self.config.engine == crate::config::TranscriptionEngine::Whisper
                && name != self.config.whisper.model;
            if other_whisper
                || matches!(
                    model_catalog::override_route(&self.config, name),
                    Ok(model_catalog::OverrideRoute::Separate { .. })
                )
            {
                return false;
            }
        }
        // The fcitx5 driver can't stream (see output::supports_streaming).
        if !output::supports_streaming(&self.config.output) {
            return false;
        }
        if let Some(section) = self.config.sentence_streaming() {
            if section.profile.is_some() && section.profile != self.recording_profile {
                return false;
            }
        }
        // Clone out of the field so the borrow doesn't overlap the
        // `&mut self` capture start below. When an idle unload (#940) or a
        // fresh setup left `transcriber_preloaded` empty, reload it here so
        // streaming mode is preserved across idle unloads.
        let transcriber = match self.transcriber_preloaded.clone() {
            Some(transcriber) => transcriber,
            None => match self.reload_resident_transcriber_for_streaming().await {
                Some(transcriber) => transcriber,
                None => return false,
            },
        };
        if transcriber.as_streaming().is_none() {
            return false;
        }
        self.note_activity();
        // For the Whisper engine, prepare_for_recording hands the terms to the
        // model manager, which keeps them only for a gpu_isolation worker, so
        // this adapter never gets them there; a recovery may also have left
        // other terms on it.
        transcriber.set_vocabulary(&self.recording_vocabulary_terms());
        self.streaming_recovery_audio.clear();
        self.streaming_pre_roll_samples = 0;
        self.streaming_stop_deadline = None;
        self.streaming_recovery_file_output_path = None;
        self.disowned_streaming_chain = None;
        self.streaming_stopped_at = None;

        // Streaming drivers bake auto_submit in at chain construction, so
        // per-app rules resolve here, at session start. Query before
        // capture starts so a slow compositor can't delay the start cue.
        let streaming_auto_submit_override =
            if self.config.output.streaming_commit == crate::config::StreamingCommit::OnStop {
                None
            } else {
                window::auto_submit_override(&self.config.output).await
            };

        let (capture, samples_rx) = match self.start_streaming_capture(track_silence).await {
            Ok(v) => v,
            Err(()) => return false,
        };

        let streaming = transcriber.as_streaming().expect("checked above");
        let partials_are_final = streaming.partials_are_final();
        self.idle_stop = None;
        let handle = match streaming.start_stream(samples_rx) {
            Ok(h) => h,
            Err(e) => {
                tracing::error!("Failed to start streaming session: {}", e);
                self.play_feedback(SoundEvent::Error);
                // Drop the capture cleanly; ignore final samples.
                let mut c = capture;
                let _ = c.stop().await;
                return false;
            }
        };

        // Batch transcription reads the output override when it has a final
        // transcript. A streaming session that types needs the same override
        // before it builds its chain, otherwise --clipboard, --type, and
        // --paste all silently use the configured default. A `--file=path`
        // (or `mode = "file"`) session accumulates into `finalized_text`
        // instead of typing, gated on `file_output_path`; its chain goes
        // unused.
        //
        // A buffered session (`[output] streaming_commit = "on_stop"`) types
        // nothing, so it gets no chain: the session holds every event, as it
        // does for text that arrives after a stop disowned the chain, and
        // `end_streaming` hands the whole transcript to the batch result
        // path. That path reads the override itself, so it stays unread here.
        let (file_output_path, chain) =
            if self.config.output.streaming_commit == crate::config::StreamingCommit::OnStop {
                (None, None)
            } else {
                let output_override = read_output_mode_override();
                let file_output_path = self.resolve_file_output_path(&output_override, None);
                let mut output_config = apply_output_override(&self.config.output, output_override);
                if let Some(submit) = streaming_auto_submit_override {
                    output_config.auto_submit = submit;
                }
                #[cfg(test)]
                let chain = self
                    .history_test_streaming_chain
                    .take()
                    .unwrap_or_else(|| output::create_output_chain(&output_config));
                #[cfg(not(test))]
                let chain = output::create_output_chain(&output_config);
                (file_output_path, Some(chain))
            };

        *audio_capture = Some(capture);
        *streaming_handle = Some(handle);
        *streaming_chain = chain;
        *state = State::Streaming {
            started_at: std::time::Instant::now(),
            model_override,
            partial_buffer: String::new(),
            finalized_text: String::new(),
            typed_chars: 0,
            file_output_path,
        };
        self.update_state("streaming");
        self.streaming_preview = self
            .config
            .output
            .resolve_streaming_preview_file()
            .map(crate::output::preview::PreviewFile::new);
        self.begin_osd_session(state);
        self.active_transcriber = Some(transcriber);
        self.history_note(|pending| pending.transcribing(0));
        let type_delay_ms = self.config.output.type_delay_ms;
        let session = if partials_are_final {
            StreamingSession::processing_partials(type_delay_ms)
        } else {
            StreamingSession::new(type_delay_ms)
        };
        *streaming_session = Some(session.with_history_context(self.history_context()));
        self.play_feedback(SoundEvent::RecordingStart);

        if let Some(cmd) = &self.config.output.pre_recording_command {
            if let Err(e) = output::run_hook(cmd, "pre_recording").await {
                tracing::warn!("{}", e);
            }
        }

        // Remember which window the user started in, so text output can
        // return focus to it (output.return_to_start_window).
        self.pin_start_window().await;

        if self.config.output.notification.on_recording_start {
            send_notification(
                "Streaming Active",
                "Listening...",
                self.config.output.notification.show_engine_icon,
                self.config.engine,
                &self.config.output.notification.urgency,
            )
            .await;
        }

        true
    }

    /// End an external-trigger (SIGUSR1 / `record start`) session that is
    /// being stopped on *any* path — the caller's own `record stop`, the
    /// silence timeout, the hard `max_duration_secs` cap, or a cancel — so
    /// the integration that started the recording is told it ended (it may
    /// not be the one that decided to stop it). Disarms the silence tracker
    /// and clears `is_external_trigger` unconditionally.
    ///
    /// `was_recording` gates whether the hook fires: pass `state.is_recording()`
    /// captured *before* mutating state. A stale `is_external_trigger` from an
    /// already-ended session (e.g. one cancelled outside
    /// `stop_active_recording`) must not fire the hook for an unrelated later
    /// SIGUSR2 that arrives while idle.
    async fn end_external_session(&mut self, was_recording: bool) {
        self.silence_tracker = None;
        let was_external = self.is_external_trigger && was_recording;
        self.is_external_trigger = false;
        if was_external {
            if let Some(cmd) = self.config.audio.external_trigger_stop_command.clone() {
                if let Err(e) = output::run_hook(&cmd, "external_trigger_stop").await {
                    tracing::warn!("{}", e);
                }
            }
        }
    }

    /// Stop whatever recording is currently active — streaming, batch
    /// (`State::Recording`), or eager — and hand it off to transcription.
    /// Shared by the SIGUSR2 handler (explicit `record stop` / compositor
    /// keybinding) and the silence-timeout auto-stop, which need identical
    /// per-state-variant stop behavior; the only difference between them is
    /// *why* the stop fired, not what happens next.
    async fn stop_active_recording(
        &mut self,
        state: &mut State,
        audio_capture: &mut Option<Box<dyn AudioCapture>>,
        streaming_chain: &mut Option<Vec<Box<dyn TextOutput>>>,
        eager_transcriber: &mut Option<Arc<dyn Transcriber>>,
    ) {
        self.disarm_dead_input_guard();

        // Notify an external-trigger caller that this session is ending,
        // regardless of why (stop, silence timeout, hard timeout) — it may
        // not be the one that decided to stop it — and disarm silence
        // tracking for the next session. Gated on the recording actually
        // being active: SIGUSR2 can arrive while idle, and a stale
        // `is_external_trigger` from an earlier session must not fire the
        // hook for an unrelated later signal.
        self.end_external_session(state.is_recording()).await;

        if state.is_streaming() {
            tracing::info!("Stopping streaming session; closing capture and disowning output");
            self.request_streaming_stop(audio_capture, streaming_chain, true)
                .await;
        } else if let State::Recording { model_override, .. } = &*state {
            let model_override = model_override.clone();

            self.start_transcription_task(state, audio_capture, model_override)
                .await;
        } else if state.is_eager_recording() {
            self.stop_eager_recording(state, audio_capture, eager_transcriber, None)
                .await;
        }
    }

    /// Stop an active eager recording, drain remaining samples, transcribe any
    /// tail, and deliver or clean up. Shared by push-to-talk release, toggle
    /// stop, external trigger / silence stop, and the max-duration cap so
    /// `eager_transcriber`, `active_transcriber`, and error teardown cannot
    /// drift across paths (#1203).
    async fn stop_eager_recording(
        &mut self,
        state: &mut State,
        audio_capture: &mut Option<Box<dyn AudioCapture>>,
        eager_transcriber: &mut Option<Arc<dyn Transcriber>>,
        capped_at: Option<Duration>,
    ) {
        let model_override = match &*state {
            State::EagerRecording { model_override, .. } => model_override.clone(),
            _ => return,
        };

        let duration = state.recording_duration().unwrap_or_default();
        if capped_at.is_none() {
            tracing::info!("Eager recording stopped ({:.1}s)", duration.as_secs_f32());
        }

        // Take the cached chunk transcriber up front so every exit path (error,
        // empty, or normal output) leaves `*eager_transcriber` cleared.
        let cached_transcriber = eager_transcriber.take();

        // Stop audio capture (or park warm) and get remaining samples
        self.current_take_pre_roll_samples = 0;
        if let Some(capture) = audio_capture.take() {
            if let Ok(final_samples) = self.finish_capture(capture, true).await {
                if let State::EagerRecording {
                    accumulated_audio, ..
                } = state
                {
                    accumulated_audio.extend(final_samples);
                }
            }
        }
        self.restore_recording_media();

        if capped_at.is_none() {
            self.play_feedback(SoundEvent::RecordingStop);
            end_recording_notification(
                "Recording Stopped",
                "Transcribing...",
                &self.config.output.notification,
                self.config.engine,
            )
            .await;
        }

        let transcriber = if let Some(selected) = cached_transcriber {
            selected
        } else {
            match self
                .get_transcriber_for_recording(model_override.as_deref())
                .await
            {
                Ok(t) => t,
                Err(()) => {
                    for (_, task) in self.eager_chunk_tasks.drain(..) {
                        task.abort();
                    }
                    self.active_transcriber = None;
                    self.reset_to_idle(state, output::PostOutputOutcome::Error)
                        .await;
                    return;
                }
            }
        };

        self.update_state("transcribing");
        if let Some(max_duration) = capped_at {
            self.notify_recording_capped(max_duration).await;
        }

        if let Some(text) = self.finish_eager_recording(state, transcriber).await {
            *state = State::Transcribing { audio: Vec::new() };
            self.handle_transcription_result(state, Ok(Ok(text))).await;
        } else {
            tracing::debug!(
                "Eager recording{} produced empty result",
                if capped_at.is_some() { " timeout" } else { "" }
            );
            self.finish_empty_eager_recording(state).await;
        }
        self.note_activity();
    }

    /// End a streaming session gracefully (called when the backend emits
    /// `Ended`, or as a teardown after an error). Stops audio capture, awaits
    /// the backend task, and drops the session locals.
    /// Start the OSD "draining" pump that publishes silent frames at
    /// ~30 Hz to keep the visualizer on screen while the streaming
    /// backend is flushing pending finals after the mic has stopped.
    /// No-op if the pump is already running or the OSD level hub is
    /// disabled.
    fn start_streaming_drain_pump(&mut self) {
        if self.streaming_drain_pump.is_some() {
            return;
        }
        if let Some(hub) = &self.level_hub {
            self.streaming_drain_pump = Some(audio::levels::spawn_silence_pump(hub.frame_sink()));
        }
    }

    /// Cut audio flow to the streaming backend immediately. Aborts the
    /// chunk-rx → streaming_tx pump so any samples still in the audio
    /// capture's buffer never reach the backend — without this, the
    /// ~50–100ms of residual samples between the user's stop press and
    /// the actual mic shutdown leak in as low-level noise and cause
    /// hallucinated trailing tokens.
    fn cut_streaming_audio(&mut self) {
        if let Some(handle) = self.level_emitter_task.take() {
            handle.abort();
        }
    }

    /// Abort the OSD draining pump (if running) so the visualizer can
    /// fade out on its idle timer once the session is fully closed.
    fn stop_streaming_drain_pump(&mut self) {
        if let Some(h) = self.streaming_drain_pump.take() {
            h.abort();
        }
    }

    /// Early-stop the streaming capture: cut audio flow to the backend,
    /// retain the capture's complete sample buffer when enabled, start the
    /// OSD silence pump, and stop (or park warm) the mic.
    async fn stop_streaming_capture(&mut self, audio_capture: &mut Option<Box<dyn AudioCapture>>) {
        self.disarm_dead_input_guard();
        self.cut_streaming_audio();
        self.start_streaming_drain_pump();
        if let Some(capture) = audio_capture.take() {
            let pre_roll_samples = std::mem::take(&mut self.current_take_pre_roll_samples);
            let live_counter = capture.captured_samples();
            match self.finish_capture(capture, true).await {
                Ok(samples) => {
                    let sample_count = if !samples.is_empty() {
                        audio::pre_roll::live_sample_count(samples.len(), pre_roll_samples) as u64
                    } else {
                        live_counter.unwrap_or(0)
                    };
                    self.history_note(|pending| pending.entry.audio_ms = sample_count / 16);
                    // Kept for `end_streaming`, which recovers the dictation
                    // from it if the backend fails before typing anything.
                    self.streaming_pre_roll_samples = pre_roll_samples;
                    self.streaming_recovery_audio = samples;
                }
                Err(error) => tracing::warn!("Streaming capture stop failed: {}", error),
            }
        }
        self.restore_recording_media();
    }

    // The event pump and private completion regressions share this exact error
    // branch. Keep it separate from capture startup, which opens real devices.
    async fn end_streaming_with_error(
        &mut self,
        error: impl std::fmt::Display,
        state: &mut State,
        audio_capture: &mut Option<Box<dyn AudioCapture>>,
        streaming_handle: &mut Option<StreamHandle>,
        streaming_session: &mut Option<StreamingSession>,
        streaming_chain: &mut Option<Vec<Box<dyn TextOutput>>>,
    ) {
        tracing::error!("Streaming backend error: {}", error);
        self.end_external_session(state.is_recording()).await;
        send_notification(
            "Streaming Error",
            &error.to_string(),
            self.config.output.notification.show_engine_icon,
            self.config.engine,
            "critical",
        )
        .await;
        self.end_streaming(
            state,
            audio_capture,
            streaming_handle,
            streaming_session,
            streaming_chain,
            StreamingEndReason::Failed(Some(error.to_string())),
        )
        .await;
    }

    /// Apply one event from the streaming backend: type its text or hold it
    /// in the session, or end the session on `Ended`, an error, or a closed
    /// channel. The event pump calls this for every event, and tests drive
    /// the same routing through it.
    async fn handle_streaming_event(
        &mut self,
        event: Option<StreamingEvent>,
        state: &mut State,
        audio_capture: &mut Option<Box<dyn AudioCapture>>,
        streaming_handle: &mut Option<StreamHandle>,
        streaming_session: &mut Option<StreamingSession>,
        streaming_chain: &mut Option<Vec<Box<dyn TextOutput>>>,
    ) {
        self.note_activity();
        // File-output sessions (`--file=path`) accumulate into
        // finalized_text via the `_silent` session methods
        // instead of typing through `chain` — there's no
        // cursor/focused window to type into, and doing so
        // anyway is exactly the leak this branch exists to
        // avoid (see the SIGUSR2 handler in `run`).
        let file_output = matches!(
            state,
            State::Streaming {
                file_output_path: Some(_),
                ..
            }
        );
        let text_event = matches!(
            event,
            Some(
                StreamingEvent::Partial { .. }
                    | StreamingEvent::Final { .. }
                    | StreamingEvent::Replace { .. }
            )
        );
        // Without a chain (a buffered session, or one a stop disowned), the
        // `else` branches hold raw text; `end_streaming` hands it to the batch
        // result path.
        match event {
            Some(StreamingEvent::Partial { text, .. }) => {
                let mut partial_error = None;
                if let Some(s) = streaming_session.as_mut() {
                    if file_output {
                        s.observe_partial_delta(&text);
                    } else if let Some(chain) = streaming_chain.as_ref() {
                        let typed = if s.processes_partials() {
                            let profile = self.recording_profile();
                            let vocabulary = self.vocabularies.for_profile(profile.as_deref());
                            let pre = self.config.output.pre_output_command.as_deref();
                            let post = self.config.output.post_output_command.as_deref();
                            s.type_processed_delta(
                                chain,
                                &text,
                                (&self.text_processor, vocabulary),
                                false,
                                pre,
                                post,
                            )
                            .await
                        } else {
                            let pre = self.config.output.pre_output_command.as_deref();
                            let post = self.config.output.post_output_command.as_deref();
                            s.type_partial_delta(chain, text, pre, post).await
                        };
                        if let Err(e) = typed {
                            tracing::warn!("Streaming partial delta type failed: {}", e);
                            partial_error = Some(e.to_string());
                        } else if !s.processes_partials() && !s.partial_at_cursor() {
                            partial_error =
                                Some("the text went to the clipboard instead".to_string());
                        }
                    } else {
                        s.observe_partial_delta(&text);
                    }
                    if let State::Streaming { typed_chars, .. } = state {
                        *typed_chars = s.typed_chars();
                    }
                }
                // A backend that revises its partials against the
                // text it believes is at the cursor gets nothing
                // right after one that was not typed there, so
                // live partial typing ends.
                if let Some((e, setting)) =
                    partial_error.zip(self.streaming_revises_typed_partials())
                {
                    self.end_streaming_with_error(
                        live_partial_output_error(&e, setting),
                        state,
                        audio_capture,
                        streaming_handle,
                        streaming_session,
                        streaming_chain,
                    )
                    .await;
                }
            }
            Some(StreamingEvent::Final { text, .. }) => {
                if let Some(s) = streaming_session.as_mut() {
                    if file_output {
                        // Raw on purpose: file-mode text is
                        // processed once, whole, at write time
                        // in end_streaming — that also catches
                        // matches spanning segment boundaries.
                        s.commit_segment_silent(&text);
                    } else if let Some(chain) = streaming_chain.as_ref() {
                        let profile = self.recording_profile();
                        let vocabulary = self.vocabularies.for_profile(profile.as_deref());
                        let pre = self.config.output.pre_output_command.as_deref();
                        let post = self.config.output.post_output_command.as_deref();
                        let committed = if s.processes_partials() {
                            s.type_processed_delta(
                                chain,
                                &text,
                                (&self.text_processor, vocabulary),
                                true,
                                pre,
                                post,
                            )
                            .await
                        } else {
                            s.commit_segment(
                                chain,
                                &text,
                                Some((&self.text_processor, vocabulary)),
                                pre,
                                post,
                            )
                            .await
                        };
                        if let Err(e) = committed {
                            tracing::error!("Streaming commit_segment failed: {}", e);
                        }
                    } else {
                        s.commit_segment_silent(&text);
                    }
                    // Mirror typed_chars onto the state for cancel-rewind.
                    if let State::Streaming {
                        typed_chars,
                        finalized_text,
                        ..
                    } = state
                    {
                        *typed_chars = s.typed_chars();
                        finalized_text.clear();
                        finalized_text.push_str(s.finalized_text());
                    }
                }
            }
            Some(StreamingEvent::Replace {
                backspace, text, ..
            }) => {
                if let Some(s) = streaming_session.as_mut() {
                    if file_output {
                        // Raw on purpose — see the Final arm.
                        s.replace_and_commit_silent(backspace, &text);
                    } else if let Some(chain) = streaming_chain.as_ref() {
                        let profile = self.recording_profile();
                        let vocabulary = self.vocabularies.for_profile(profile.as_deref());
                        if let Err(e) = s
                            .replace_and_commit(
                                chain,
                                backspace,
                                &text,
                                Some((&self.text_processor, vocabulary)),
                                self.config.output.pre_output_command.as_deref(),
                                self.config.output.post_output_command.as_deref(),
                            )
                            .await
                        {
                            tracing::error!("Streaming replace_and_commit failed: {}", e);
                        }
                    } else {
                        s.replace_and_commit_silent(backspace, &text);
                    }
                    if let State::Streaming {
                        typed_chars,
                        finalized_text,
                        ..
                    } = state
                    {
                        *typed_chars = s.typed_chars();
                        finalized_text.clear();
                        finalized_text.push_str(s.finalized_text());
                    }
                }
            }
            Some(StreamingEvent::RevisePartial {
                backspace, text, ..
            }) => {
                let mut revise_error = None;
                if let Some(s) = streaming_session.as_mut() {
                    if file_output {
                        s.revise_partial_silent(backspace, &text);
                    } else if let Some(chain) = streaming_chain.as_ref() {
                        if let Err(e) = s
                            .revise_partial(
                                chain,
                                backspace,
                                &text,
                                self.config.output.pre_output_command.as_deref(),
                                self.config.output.post_output_command.as_deref(),
                            )
                            .await
                        {
                            revise_error = Some(e);
                        }
                    } else {
                        s.revise_partial_silent(backspace, &text);
                    }
                    if let State::Streaming {
                        typed_chars,
                        partial_buffer,
                        ..
                    } = state
                    {
                        *typed_chars = s.typed_chars();
                        partial_buffer.clear();
                        partial_buffer.push_str(s.partial());
                    }
                }
                // A failed revision leaves the cursor out of step
                // with the backend's transcript, so later revisions
                // would edit the wrong characters. Stop here and
                // leave the visible text in place.
                if let Some(e) = revise_error {
                    let setting = self
                        .streaming_revises_typed_partials()
                        .unwrap_or("turning live partials off");
                    self.end_streaming_with_error(
                        live_partial_output_error(&e, setting),
                        state,
                        audio_capture,
                        streaming_handle,
                        streaming_session,
                        streaming_chain,
                    )
                    .await;
                }
            }
            Some(StreamingEvent::Idle(IdleEvent::Warning { left })) => {
                let at = tokio::time::Instant::now() + left;
                self.idle_stop = Some((at, u64::MAX));
                self.announce_idle_stop().await;
            }
            Some(StreamingEvent::Idle(IdleEvent::Resumed)) => {
                self.idle_stop = None;
                self.notify_live_dictation("Listening...", Lifetime::Millis(1500))
                    .await;
            }
            Some(StreamingEvent::Idle(IdleEvent::Stop)) => {
                tracing::info!("Nothing dictated for a while, stopping the live dictation");
                self.idle_stop = None;
                self.history_note(|p| p.entry.ended_by = crate::history::EndedBy::Silence);
                self.end_external_session(state.is_recording()).await;
                self.request_streaming_stop(audio_capture, streaming_chain, true)
                    .await;
                self.notify_live_dictation(
                    "Stopped: no speech for a while.",
                    Lifetime::Millis(4000),
                )
                .await;
            }
            Some(StreamingEvent::Error(err)) => {
                self.end_streaming_with_error(
                    err,
                    state,
                    audio_capture,
                    streaming_handle,
                    streaming_session,
                    streaming_chain,
                )
                .await;
            }
            Some(StreamingEvent::Ended) => {
                self.end_streaming(
                    state,
                    audio_capture,
                    streaming_handle,
                    streaming_session,
                    streaming_chain,
                    StreamingEndReason::Completed,
                )
                .await;
            }
            None => {
                self.end_streaming(
                    state,
                    audio_capture,
                    streaming_handle,
                    streaming_session,
                    streaming_chain,
                    StreamingEndReason::Failed(None),
                )
                .await;
            }
        }
        if text_event {
            if let (Some(preview), Some(session)) =
                (self.streaming_preview.as_mut(), streaming_session.as_ref())
            {
                preview.update(&session.live_text());
            }
        }
    }

    async fn notify_live_dictation(&self, body: &str, lifetime: Lifetime) {
        send_notification_with_lifetime(
            "Live Dictation",
            body,
            self.config.output.notification.show_engine_icon,
            self.config.engine,
            &self.config.output.notification.urgency,
            lifetime,
        )
        .await;
    }

    /// Count down to an idle stop: one notification, replaced every second.
    /// Where a notification can not be replaced, it is shown only once.
    async fn announce_idle_stop(&mut self) {
        let Some((at, announced)) = self.idle_stop else {
            return;
        };
        let left = at.saturating_duration_since(tokio::time::Instant::now());
        let left = left.as_secs_f32().ceil() as u64;
        if !idle_notice_due(left, announced, notification::replaces_previous()) {
            return;
        }
        self.idle_stop = Some((at, left));
        self.notify_live_dictation(
            &format!("Stops in {left}s unless you say something."),
            Lifetime::Millis(1500),
        )
        .await;
    }

    /// Stop the microphone for a streaming session and arm the stop
    /// watchdog. With `disown_output`, take the typing surface away so
    /// anything the backend still sends lands in the session silently
    /// instead of typing into whatever window has focus by then.
    /// `end_streaming` delivers it once, when the session ends: through the
    /// batch output path if nothing was typed, else after the typed text.
    async fn request_streaming_stop(
        &mut self,
        audio_capture: &mut Option<Box<dyn AudioCapture>>,
        streaming_chain: &mut Option<Vec<Box<dyn TextOutput>>>,
        disown_output: bool,
    ) {
        if self.streaming_stopped_at.is_none() {
            self.streaming_stopped_at = Some(std::time::Instant::now());
        }
        let was_recording = audio_capture.is_some();
        self.stop_streaming_capture(audio_capture).await;
        if was_recording {
            self.play_feedback(SoundEvent::RecordingStop);
        }
        self.arm_streaming_stop_watchdog();
        // A repeated stop while the backend drains has no chain left to
        // take; it must not drop the one the first stop kept.
        if disown_output {
            if let Some(chain) = streaming_chain.take() {
                self.disowned_streaming_chain = Some(chain);
            }
        }
    }

    /// The setting that turns off the active backend's revisable live
    /// partials, when it has them.
    fn streaming_revises_typed_partials(&self) -> Option<&'static str> {
        self.active_transcriber
            .as_ref()
            .and_then(|transcriber| transcriber.as_streaming())
            .and_then(|streaming| streaming.revises_typed_partials())
    }

    /// Log how long the streaming session took from its stop request to the
    /// delivery of its last text, once, at info so it can be measured for
    /// every engine. `how` names the path the text took.
    fn log_stop_to_delivery(&mut self, how: &str) {
        if let Some(stopped_at) = self.streaming_stopped_at.take() {
            tracing::info!(
                "Streaming stop to delivered text: {} ms ({} engine, {how})",
                stopped_at.elapsed().as_millis(),
                self.config.engine.name()
            );
        }
    }

    fn streaming_recovery_enabled(&self) -> bool {
        self.config.streaming_recovery.unwrap_or_default().enabled
    }

    fn arm_streaming_stop_watchdog(&mut self) {
        // The bound runs from the first stop request. A repeated stop while
        // the backend drains must not push the deadline out again.
        if self.streaming_stop_deadline.is_some() {
            return;
        }
        let timeout_secs = self
            .config
            .streaming_recovery
            .unwrap_or_default()
            .stop_timeout_secs
            .clamp(1, 120);
        self.streaming_stop_deadline =
            Some(tokio::time::Instant::now() + Duration::from_secs(timeout_secs));
    }

    /// End a streaming session: after the backend's `Ended`, after an
    /// error, or when the stop watchdog fires. Never waits on the backend
    /// task; it is cancelled and aborted, so a backend stuck on a dead
    /// socket cannot hold the daemon.
    ///
    /// A session that typed text types what arrived after a stop disowned
    /// the typing surface, once, after the typed text (see
    /// `StreamingSession::deliver_held`). One that typed nothing recovers
    /// retained audio after a failure or an empty result, and text that
    /// arrived after the stop goes through the batch output path.
    async fn end_streaming(
        &mut self,
        state: &mut State,
        audio_capture: &mut Option<Box<dyn AudioCapture>>,
        streaming_handle: &mut Option<StreamHandle>,
        streaming_session: &mut Option<StreamingSession>,
        streaming_chain: &mut Option<Vec<Box<dyn TextOutput>>>,
        reason: StreamingEndReason,
    ) {
        self.note_activity();
        // The last words land before the session goes; the file is emptied
        // when the dictation is over (see update_state).
        if let Some(mut preview) = self.streaming_preview.take() {
            preview.flush();
        }
        self.stop_streaming_capture(audio_capture).await;
        if let Some(handle) = streaming_handle.take() {
            let _ = handle.cancel.send(());
            handle.task.abort();
        }
        self.stop_streaming_drain_pump();
        self.streaming_stop_deadline = None;
        self.idle_stop = None;
        let samples = std::mem::take(&mut self.streaming_recovery_audio);
        let disowned_chain = self.disowned_streaming_chain.take();

        // Fold any leftover `partial` in first: the sliding-window engine
        // can confirm a whole short utterance as a single Partial and leave
        // nothing for `final_flush` to send as Final. See
        // `finalize_pending_partial`.
        if let Some(session) = streaming_session.as_mut() {
            session.finalize_pending_partial();
        }
        let file_output_path = match &*state {
            State::Streaming {
                file_output_path, ..
            } => file_output_path.clone(),
            _ => None,
        };
        // Flush any text a partial-processing session held back in case a
        // spoken phrase continued (see `TextProcessor::stable_prefix_len`),
        // including deltas that arrived while draining after a stop.
        if file_output_path.is_none() {
            let disowned = streaming_chain.is_none();
            if let (Some(chain), Some(session)) = (
                streaming_chain.as_deref().or(disowned_chain.as_deref()),
                streaming_session.as_mut(),
            ) {
                if session.has_processed_source() {
                    if disowned {
                        self.restore_start_window().await;
                    }
                    let profile = self.recording_profile();
                    let vocabulary = self.vocabularies.for_profile(profile.as_deref());
                    let output = &self.config.output;
                    let wait_for_modifier_release = disowned && output.wait_for_modifier_release;
                    let modifier_release_timeout = if disowned {
                        Duration::from_millis(output.modifier_release_timeout_ms)
                    } else {
                        Duration::from_millis(0)
                    };
                    if let Err(e) = session
                        .type_processed_delta_with_options(
                            chain,
                            "",
                            (&self.text_processor, vocabulary),
                            true,
                            output.pre_output_command.as_deref(),
                            output.post_output_command.as_deref(),
                            wait_for_modifier_release,
                            modifier_release_timeout,
                        )
                        .await
                    {
                        tracing::error!("Streaming text flush failed: {}", e);
                    }
                }
            }
        }
        let typed_chars = streaming_session
            .as_ref()
            .map_or(0, StreamingSession::typed_chars);
        let held = streaming_session
            .as_ref()
            .map(|s| s.finalized_text().to_string())
            .unwrap_or_default();

        let failure = match &reason {
            StreamingEndReason::Failed(error) => Some(error.clone()),
            StreamingEndReason::Completed => None,
        };
        if typed_chars == 0 {
            // Empty for a session that keeps no recording: it just ends.
            let recover = self.streaming_recovery_enabled()
                && !samples.is_empty()
                && (failure.is_some()
                    || (held.trim().is_empty() && self.empty_stream_has_speech(&samples)));
            if recover {
                *streaming_session = None;
                *streaming_chain = None;
                self.recover_streaming_audio(state, file_output_path, samples)
                    .await;
                return;
            }
            // Only text the session held silently because it had no typing
            // surface: a buffered session never gets one, and a stop disowns
            // it. With the chain still attached, the text already went
            // through it, delivered or failed, and must not be sent again.
            if file_output_path.is_none() && streaming_chain.is_none() && !held.trim().is_empty() {
                *streaming_session = None;
                *streaming_chain = None;
                self.deliver_buffered_streaming_text(state, held, samples);
                return;
            }
        }
        // Return focus to the window the recording started in. Streaming
        // types finalized segments live while the hotkey is held, so those
        // segments followed whatever window had focus at the time (a known
        // limitation, see docs/CONFIGURATION.md); restoring focus here at
        // least returns the user home for everything that follows. File-
        // output sessions never typed anything, so they keep focus alone.
        // The recovery and buffered-delivery hand-offs above keep the pin:
        // they finish through the batch output path, which restores it.
        // Text the backend sent after a stop disowned the typing surface,
        // following text that was typed: type it now, once, after that
        // text. The stop watchdog bounds when this runs, as it bounds the
        // batch delivery above. Deepgram sends the segment spoken last only
        // in answer to the stop, so without this the end of a dictation
        // stopped by `voxtype record stop` would never be typed.
        if file_output_path.is_none() {
            self.restore_start_window().await;
            if let (Some(chain), Some(session)) =
                (disowned_chain.as_deref(), streaming_session.as_mut())
            {
                let profile = self.recording_profile();
                let vocabulary = self.vocabularies.for_profile(profile.as_deref());
                let output = &self.config.output;
                if let Err(e) = session
                    .deliver_held(
                        chain,
                        Some((&self.text_processor, vocabulary)),
                        output.pre_output_command.as_deref(),
                        output.post_output_command.as_deref(),
                        output.wait_for_modifier_release,
                        Duration::from_millis(output.modifier_release_timeout_ms),
                    )
                    .await
                {
                    tracing::error!("Streaming held text delivery failed: {}", e);
                }
            }
            self.log_stop_to_delivery("typed at the cursor");
        }
        let failure_error = failure.as_ref().and_then(|err| err.clone());
        if let Some(Some(error)) = failure {
            self.history_note(|pending| {
                pending.outcome(crate::history::Outcome::TranscriptionFailed, Some(error))
            });
            self.publish_osd_outcome(osd::session::OutcomeKind::Error, 0);
        }

        if let Some(engine) = self.active_transcriber.take() {
            self.history_transcriber_metadata(engine.as_ref());
        }
        self.history_note(|pending| pending.transcribed());

        // File-output sessions (`--file=path`) never typed anything as
        // they went — see the event pump's `file_output` branch — so the
        // accumulated text only exists in the session. Write it out now,
        // before the session is dropped below. Mirrors the classic
        // (non-streaming) path's file handling: the output hooks wrap the
        // write and a failed write falls back to the clipboard.
        if let Some(output_path) = file_output_path {
            *streaming_session = None;
            *streaming_chain = None;

            // The session accumulated raw engine output (the event pump's
            // file_output branches deliberately skip per-segment
            // processing), so this is where the transcript becomes final:
            // apply replacements and spoken punctuation over the whole
            // text, same as the batch path does before writing (#669).
            let profile = self.recording_profile();
            let vocabulary = self.vocabularies.for_profile(profile.as_deref());
            let raw_text = held;
            let final_text = self
                .text_processor
                .process_with_vocabulary(&raw_text, vocabulary);
            self.history_note(|p| p.texts(&raw_text, &final_text));

            // A client blocked in `record stop --wait` needs the completion
            // sidecar whichever engine produced the text; without it the
            // wait can only end at its own timeout or, once the daemon is
            // idle, as a spurious `empty`. Nothing transcribed is reported
            // the way the batch path reports it: no file, an `empty` record
            // (or `error` when the stream ended with a failure).
            if final_text.trim().is_empty() {
                tracing::info!(
                    "Streamed transcription was empty; nothing written to {:?}",
                    output_path
                );
                let outcome = match failure_error.as_deref() {
                    Some(err) => TranscriptOutcome::error(err),
                    None => TranscriptOutcome::empty(),
                };
                write_result_sidecar(&output_path, &outcome);
                if failure_error.is_none() {
                    self.publish_osd_outcome(osd::session::OutcomeKind::Empty, 0);
                }
                output::deferred_notice::flush().await;
                *state = State::Idle;
                self.update_state("idle");
                self.discard_recording_overrides();
                return;
            }

            let delivery = self.deliver_file_output(&output_path, &final_text).await;
            {
                let (fell_back, error) = match &delivery {
                    FileDelivery::Written => (false, None),
                    FileDelivery::FellBack(_) => (true, None),
                    FileDelivery::Lost(err) => (false, Some(err.to_string())),
                };
                let fallback_text =
                    fell_back.then(|| output::delivered_form(&final_text).into_owned());
                self.history_note(|p| {
                    if let Some(text) = &fallback_text {
                        p.delivered_text(text);
                    }
                    p.entry.output = Some(crate::history::OutputInfo {
                        mode: "file".into(),
                        driver: Some(if fell_back { "clipboard" } else { "file" }.into()),
                        fell_back,
                    });
                    if let Some(err) = error {
                        p.outcome(crate::history::Outcome::OutputFailed, Some(err));
                    }
                });
            }
            match delivery {
                FileDelivery::Written => {
                    let mode_str = match self.config.output.file_mode {
                        FileMode::Overwrite => "wrote",
                        FileMode::Append => "appended",
                    };
                    tracing::info!("{} streamed transcription to {:?}", mode_str, output_path);
                    write_result_sidecar(
                        &output_path,
                        &TranscriptOutcome::ok(final_text.chars().count()),
                    );
                    self.publish_osd_text_outcome(&final_text);
                    self.play_feedback(SoundEvent::TranscriptionComplete);
                }
                FileDelivery::FellBack(err) => {
                    write_result_sidecar(
                        &output_path,
                        &TranscriptOutcome::error(&format!(
                            "{err}; copied to the clipboard instead"
                        )),
                    );
                    self.publish_osd_text_outcome(&final_text);
                    self.play_feedback(SoundEvent::TranscriptionComplete);
                }
                FileDelivery::Lost(err) => {
                    write_result_sidecar(&output_path, &TranscriptOutcome::error(&err));
                    self.publish_osd_outcome(osd::session::OutcomeKind::OutputFailed, 0);
                    self.play_feedback(SoundEvent::Error);
                }
            }
            output::deferred_notice::flush().await;
            self.log_stop_to_delivery("file output");

            *state = State::Idle;
            self.update_state("idle");
            self.discard_recording_overrides();
            return;
        }

        // Each piece went through the output chain, which changes one
        // character for another and never the count, so the whole text in
        // its delivered form is the pieces as they were delivered.
        let streamed = streaming_session
            .as_ref()
            .map(|s| output::delivered_form(s.finalized_text()).into_owned())
            .unwrap_or_default();
        let raw = streaming_session
            .as_ref()
            .map(StreamingSession::history_raw_text)
            .unwrap_or_default();
        let output_error = streaming_session
            .as_ref()
            .and_then(|session| session.output_error())
            .map(str::to_owned);
        let delivery = streaming_session
            .as_ref()
            .and_then(|session| session.last_delivery())
            .cloned();
        let post_outcome = if output_error.is_some() {
            output::PostOutputOutcome::Error
        } else if streamed.is_empty() {
            output::PostOutputOutcome::Empty
        } else {
            output::PostOutputOutcome::Done
        };
        {
            let mode = format!("{:?}", self.config.output.mode).to_lowercase();
            self.history_note(|p| {
                p.texts(&raw, &streamed);
                p.entry.output = Some(crate::history::OutputInfo {
                    mode,
                    driver: delivery.as_ref().map(|delivery| delivery.driver.clone()),
                    fell_back: delivery.as_ref().is_some_and(|delivery| delivery.fell_back),
                });
                if let Some(error) = output_error {
                    p.outcome(crate::history::Outcome::OutputFailed, Some(error));
                }
            });
        }
        self.publish_osd_text_outcome(&streamed);
        *streaming_session = None;
        *streaming_chain = None;

        self.play_feedback(SoundEvent::TranscriptionComplete);

        if self.config.output.notification.on_recording_stop {
            send_notification(
                "Streaming Stopped",
                "Streaming session ended",
                self.config.output.notification.show_engine_icon,
                self.config.engine,
                &self.config.output.notification.urgency,
            )
            .await;
        }

        if let Some(cmd) = &self.config.output.post_output_command {
            if let Err(e) = output::run_post_output_hook(cmd, post_outcome).await {
                tracing::warn!("{}", e);
            }
        }
        output::deferred_notice::flush().await;

        *state = State::Idle;
        self.update_state("idle");
        self.discard_recording_overrides();
    }

    /// Whether a session that ended normally with no text should recover
    /// its audio. The engine already heard that audio and returned nothing,
    /// and a batch retry on silence can return a hallucination instead, so
    /// the audio must hold speech. A configured `[vad]` is applied by
    /// [`Self::recover_streaming_audio`] itself; without one, the energy
    /// detector decides here, on the audio with its mean removed: the
    /// detector measures plain loudness, so a microphone's DC offset would
    /// otherwise count every frame as speech.
    fn empty_stream_has_speech(&self, samples: &[f32]) -> bool {
        if self.vad.is_some() {
            return true;
        }
        let mean = samples.iter().map(|&s| f64::from(s)).sum::<f64>() / samples.len() as f64;
        let centred: Vec<f32> = samples.iter().map(|&s| s - mean as f32).collect();
        let detector = crate::vad::EnergyVad::new(&self.config.vad);
        match crate::vad::VoiceActivityDetector::detect(&detector, &centred) {
            Ok(result) => {
                if !result.has_speech {
                    tracing::debug!(
                        "Streaming session ended empty on audio with no speech; not recovering"
                    );
                }
                result.has_speech
            }
            Err(error) => {
                tracing::warn!(
                    "Speech check of an empty streaming result failed, recovering anyway: {}",
                    error
                );
                true
            }
        }
    }

    /// Deliver text a streaming session held but never typed (a buffered
    /// session's transcript, or text that arrived after the stop disowned
    /// the typing surface) through the ordinary batch result path: text
    /// processing, post-processing, history and the output chain, exactly
    /// like a batch dictation.
    ///
    /// With `[output] streaming_final_pass` a buffered session's recording
    /// is first transcribed again by the same engine's batch path (see
    /// [`final_pass`]), and the held text is the fallback.
    fn deliver_buffered_streaming_text(
        &mut self,
        state: &mut State,
        text: String,
        samples: Vec<f32>,
    ) {
        tracing::info!("Delivering buffered streaming text through normal output");
        *state = State::Transcribing { audio: Vec::new() };
        self.update_state("transcribing");
        // The engine that produced the text stays in `active_transcriber`:
        // the result handler records its measured facts in history, as
        // end_streaming does for a session that typed.
        let batch = (self.config.output.streaming_commit == crate::config::StreamingCommit::OnStop
            && self.config.output.streaming_final_pass
            && !samples.is_empty())
        .then(|| self.active_transcriber.clone())
        .flatten();
        self.transcription_task = Some(tokio::task::spawn_blocking(move || {
            Ok(match batch {
                Some(transcriber) => final_pass(transcriber.as_ref(), &samples, text),
                None => text,
            })
        }));
    }

    /// Recover a streaming dictation that failed before it typed anything:
    /// run the capture's retained audio through batch transcription and
    /// the ordinary batch result path.
    ///
    /// A cloud engine (Soniox, Deepgram, ElevenLabs) that just lost its connection is
    /// the least likely thing to transcribe this audio, so it recovers with
    /// the configured `[whisper]` backend first. A local engine recovers with
    /// its own batch path, which is already loaded. Either way the other
    /// one is the fallback, because any transcript beats losing it.
    async fn recover_streaming_audio(
        &mut self,
        state: &mut State,
        file_output_path: Option<PathBuf>,
        mut samples: Vec<f32>,
    ) {
        // Batch output resolves its file target from one-shot overrides
        // that a typing streaming start already consumed; carry it across.
        // A buffered session left the override for the batch result path,
        // and passes `None` here.
        self.streaming_recovery_file_output_path = file_output_path;
        let pre_roll_samples = std::mem::take(&mut self.streaming_pre_roll_samples);
        let live_samples = audio::pre_roll::live_sample_count(samples.len(), pre_roll_samples);
        self.history_note(|p| p.transcribing(live_samples));

        let live_duration = live_samples as f32 / 16000.0;
        let mut audio_duration = samples.len() as f32 / 16000.0;
        if live_duration < 0.3 {
            tracing::debug!(
                "Recovered recording too short ({:.2}s live, {} pre-roll samples), ignoring",
                live_duration,
                pre_roll_samples
            );
            self.publish_empty_outcome();
            self.publish_osd_outcome(osd::session::OutcomeKind::TooShort, 0);
            self.reset_to_idle(state, output::PostOutputOutcome::Empty)
                .await;
            return;
        }
        if let Some(vad) = &self.vad {
            match vad.detect(&samples) {
                Ok(result) if !result.has_speech => {
                    self.report_no_speech(&result).await;
                    self.publish_empty_outcome();
                    self.reset_to_idle(state, output::PostOutputOutcome::Empty)
                        .await;
                    return;
                }
                Ok(result) => {
                    tracing::debug!(
                        "Speech detected in recovered audio: {:.2}s ({:.1}%)",
                        result.speech_duration_secs,
                        result.speech_ratio * 100.0
                    );
                    if crate::vad::trim_trailing_silence(&mut samples, &result) {
                        let trimmed_duration = samples.len() as f32 / 16000.0;
                        tracing::debug!(
                            "Trimmed trailing silence in recovered audio: {:.2}s -> {:.2}s (last speech at {:.2}s)",
                            audio_duration,
                            trimmed_duration,
                            result.last_speech_end_secs.unwrap_or(0.0)
                        );
                        audio_duration = trimmed_duration;
                    }
                }
                Err(error) => tracing::warn!(
                    "VAD failed for recovered audio, proceeding anyway: {}",
                    error
                ),
            }
        }

        let prefer_whisper =
            self.config.engine.info().location == crate::config::EngineLocation::Cloud;
        let fallback = if prefer_whisper { "Whisper" } else { "batch" };
        tracing::warn!(
            "Streaming session ended without text; recovering {:.1}s with {} transcription",
            audio_duration,
            fallback
        );
        self.transcribing_pre_roll_samples = pre_roll_samples;
        *state = State::Transcribing {
            audio: samples.clone(),
        };
        self.update_state("transcribing");

        let vocabulary = self.recording_vocabulary_terms();
        let preloaded = self.transcriber_preloaded.clone();
        let running_config = self.config.clone();
        let mut whisper_config = self.config.clone();
        whisper_config.engine = crate::config::TranscriptionEngine::Whisper;
        self.active_transcriber = None;
        self.transcription_task = Some(tokio::task::spawn_blocking(move || {
            let build = |whisper: bool| -> std::result::Result<
                Arc<dyn Transcriber>,
                crate::error::TranscribeError,
            > {
                let transcriber = match (whisper, preloaded.clone()) {
                    (true, _) => {
                        crate::transcribe::create_transcriber(&whisper_config).map(Arc::from)
                    }
                    (false, Some(running)) => Ok(running),
                    (false, None) => {
                        crate::transcribe::create_transcriber(&running_config).map(Arc::from)
                    }
                }?;
                transcriber.set_vocabulary(&vocabulary);
                Ok(transcriber)
            };
            match build(prefer_whisper) {
                Ok(transcriber) => transcriber.transcribe(&samples),
                Err(error) => {
                    tracing::warn!(
                        "Recovery transcriber unavailable ({error}); trying the other one"
                    );
                    build(!prefer_whisper)?.transcribe(&samples)
                }
            }
        }));
        send_notification(
            "Dictation Recovered",
            &format!(
                "Streaming ended before it typed anything. Transcribing the recording with {} instead.",
                if prefer_whisper { "Whisper" } else { "batch transcription" }
            ),
            self.config.output.notification.show_engine_icon,
            self.config.engine,
            "normal",
        )
        .await;
    }

    /// Current `[history]` settings refreshed from disk (so `voxtype history pause`
    /// takes effect immediately on the next cancel/recover check).
    fn current_history_config(&self) -> crate::config::HistoryConfig {
        let mut recorder = self.history.lock().unwrap_or_else(|e| e.into_inner());
        recorder.refresh().clone()
    }

    /// Whether the current take is private (history paused or focused in an
    /// excluded app such as a password manager) and must not be buffered in
    /// [`CancelledTakeBuffer`] (#1193).
    async fn is_current_take_private(&self) -> bool {
        let history = self.current_history_config();
        #[cfg(test)]
        {
            let apps: Vec<&str> = self.test_focused_app.as_deref().into_iter().collect();
            cancel_recovery::is_private_take(&history, &apps)
        }
        #[cfg(not(test))]
        {
            let focused = crate::history::focus::focused_window().await;
            let apps: Vec<&str> = focused
                .as_ref()
                .map(|w| w.app.as_str())
                .into_iter()
                .collect();
            cancel_recovery::is_private_take(&history, &apps)
        }
    }

    /// Snapshot pending per-recording output overrides without deleting the
    /// runtime files (used before `discard_recording_overrides` on cancel).
    fn snapshot_output_overrides(
        &self,
        file_output_path: Option<&Path>,
    ) -> cancel_recovery::PendingOutputOverrides {
        let mut overrides = self.pending_output_overrides.clone().unwrap_or_else(|| {
            cancel_recovery::PendingOutputOverrides::peek_from_dir(&Config::runtime_dir())
        });
        if overrides.output_mode_raw.is_none() {
            if let Some(path) = file_output_path {
                overrides.output_mode_raw = Some(format!("file:{}", path.display()));
            }
        }
        overrides
    }

    /// Publish `recover_result` if the current dictation was started by
    /// `voxtype record recover`, so `--wait` never hangs on any exit path.
    fn finish_recover_result(&mut self, status: &str, chars: usize, message: Option<&str>) {
        if std::mem::take(&mut self.recovering_cancelled_take) {
            cancel_recovery::write_recover_result(&Config::runtime_dir(), status, chars, message);
        }
    }

    /// Evaluate a cancelled take and hold it in memory if it meets the
    /// privacy, duration (>= 2.0 s live), and speech (>= 1.0 s) criteria (#1193).
    async fn consider_buffer_cancelled_take(
        &mut self,
        samples: Vec<f32>,
        pre_roll_samples: usize,
        context: cancel_recovery::CancelledTakeContext,
    ) {
        if samples.is_empty() {
            return;
        }
        let is_private = self.is_current_take_private().await;
        let live_secs =
            audio::pre_roll::live_sample_count(samples.len(), pre_roll_samples) as f32 / 16_000.0;
        let decision = self.cancelled_take.consider_store(
            cancel_recovery::CancelledTake {
                samples,
                pre_roll_samples,
                context,
            },
            self.vad.as_deref(),
            &self.config.vad,
            is_private,
            Instant::now(),
        );
        match decision {
            cancel_recovery::StoreDecision::Stored => tracing::info!(
                "Kept cancelled dictation in memory ({:.1}s live audio; run `voxtype record recover` within 10 minutes)",
                live_secs
            ),
            cancel_recovery::StoreDecision::SkippedPrivate => tracing::debug!(
                "Cancelled dictation not buffered for recovery (private session or excluded app)"
            ),
            cancel_recovery::StoreDecision::SkippedTooShort => tracing::debug!(
                "Cancelled dictation not buffered for recovery ({:.2}s live < {:.1}s)",
                live_secs,
                cancel_recovery::MIN_TOTAL_DURATION_SECS
            ),
            cancel_recovery::StoreDecision::SkippedInsufficientSpeech => tracing::debug!(
                "Cancelled dictation not buffered for recovery (less than {:.1}s of speech)",
                cancel_recovery::MIN_SPEECH_DURATION_SECS
            ),
        }
    }

    /// Prepare the configured transcriber for a recovered cancelled take when
    /// `on_demand_loading` is enabled and no language/separate-model/setup load
    /// is already handling it (#1193).
    fn prepare_model_for_recovery(&mut self, model_override: Option<&str>) {
        if self.recording_language.is_some() || self.setup_loading() {
            return;
        }
        if let Some(name) = model_override {
            if matches!(
                model_catalog::override_route(&self.config, name),
                Ok(model_catalog::OverrideRoute::Separate { .. })
            ) {
                return;
            }
        }
        if !self.config.on_demand_loading() || self.model_load_task.is_some() {
            return;
        }
        let vocabulary = self.recording_vocabulary_terms();
        self.model_load_error = None;
        match self.dispatch_engine() {
            crate::config::TranscriptionEngine::Whisper => {
                let config = self.config.whisper.clone();
                let inference = self.config.inference.clone();
                let config_path = self.config_path.clone();
                let model_to_load = model_override.map(str::to_string);
                self.model_load_task = Some(tokio::task::spawn_blocking(move || {
                    let mut temp_manager =
                        ModelManager::new(&config, config_path).with_inference(&inference);
                    let transcriber = temp_manager.get_transcriber(model_to_load.as_deref())?;
                    transcriber.set_vocabulary(&vocabulary);
                    Ok(transcriber)
                }));
            }
            _ => {
                let config = self.config.clone();
                self.model_load_task = Some(tokio::task::spawn_blocking(move || {
                    let transcriber: Arc<dyn Transcriber> =
                        Arc::from(crate::transcribe::create_transcriber(&config)?);
                    transcriber.set_vocabulary(&vocabulary);
                    Ok(transcriber)
                }));
            }
        }
    }

    /// Handle a `voxtype record recover` trigger: restore the buffered
    /// cancelled take (if any, not expired, and not paused) and transcribe +
    /// deliver it with its original context (#1193).
    async fn recover_cancelled_take(&mut self, state: &mut State) {
        if !state.is_idle() {
            let msg = format!(
                "Cannot recover cancelled dictation while daemon is {} (stop or cancel it first).",
                state
            );
            tracing::info!("{msg}");
            cancel_recovery::write_recover_result(&Config::runtime_dir(), "error", 0, Some(&msg));
            remove_recover_trigger();
            notification::send_status(
                "Nothing recovered",
                &msg,
                &self.config.output.notification.urgency,
                Lifetime::Millis(4000),
            )
            .await;
            return;
        }

        // If the user paused history after cancelling, drop any buffered take
        // rather than surfacing it.
        if self.current_history_config().paused {
            self.cancelled_take.clear();
        }

        let Some(take) = self.cancelled_take.take() else {
            let msg = "No recoverable cancelled dictation is available (nothing was cancelled, \
                       it was too short or private, or the 10-minute recovery window expired).";
            tracing::info!("{msg}");
            cancel_recovery::write_recover_result(&Config::runtime_dir(), "empty", 0, Some(msg));
            remove_recover_trigger();
            self.play_feedback(SoundEvent::Error);
            notification::send_status(
                "Nothing to recover",
                "No recent cancelled dictation is available to recover.",
                &self.config.output.notification.urgency,
                Lifetime::Millis(4000),
            )
            .await;
            return;
        };

        // Trigger acknowledged: `recover_result` will be published once
        // transcription and delivery finish (or fail).
        remove_recover_trigger();

        let cancel_recovery::CancelledTake {
            mut samples,
            pre_roll_samples,
            context,
        } = take;

        self.select_setup_for_recording(context.profile.as_deref())
            .await;
        self.recording_profile = context.profile;
        self.vocabularies
            .refresh_for_profile(self.recording_profile.as_deref());
        self.recording_language = context.language_override;
        self.recording_post_process = context.post_process_override;
        self.pending_output_overrides =
            (!context.output_overrides.is_empty()).then_some(context.output_overrides);
        self.pinned_start_window = context.start_window;
        self.session_text_is_english = match &self.recording_language {
            Some(language) => crate::setup::lard::is_english(language.config.text_language()),
            None => self.override_text_is_english(context.model_override.as_deref()),
        };
        self.recovering_cancelled_take = true;

        let mut speech_secs: Option<f32> = None;
        if let Some(ref vad) = self.vad {
            match vad.detect(&samples) {
                Ok(result) if result.has_speech => {
                    speech_secs = Some(result.speech_duration_secs);
                    let _ = crate::vad::trim_trailing_silence(&mut samples, &result);
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(
                        "VAD trim failed on recovered cancelled take, proceeding anyway: {error}"
                    );
                }
            }
        }

        let live_samples = audio::pre_roll::live_sample_count(samples.len(), pre_roll_samples);
        let audio_duration = samples.len() as f32 / 16_000.0;
        tracing::info!(
            "Recovering cancelled dictation ({:.1}s of audio)...",
            audio_duration
        );

        let model_override = context.model_override;
        self.prepare_model_for_recovery(model_override.as_deref());

        self.dictation_timing = Some(DictationTiming {
            audio_secs: audio_duration,
            speech_secs,
        });
        self.transcribing_pre_roll_samples = pre_roll_samples;
        self.transcribing_model_override = model_override.clone();
        *state = State::Transcribing {
            audio: samples.clone(),
        };
        self.history_begin(state);
        self.history_note(|p| p.transcribing(live_samples));
        self.update_state("transcribing");

        let transcriber = match self
            .get_transcriber_for_recording(model_override.as_deref())
            .await
        {
            Ok(transcriber) => transcriber,
            Err(()) => {
                self.history_note(|p| {
                    p.outcome(
                        crate::history::Outcome::TranscriptionFailed,
                        Some("the model could not be loaded".into()),
                    )
                });
                self.finish_recover_result("error", 0, Some("the model could not be loaded"));
                self.reset_to_idle(state, output::PostOutputOutcome::Error)
                    .await;
                return;
            }
        };

        self.active_transcriber = Some(transcriber.clone());
        self.transcription_task = Some(tokio::task::spawn_blocking(move || {
            transcriber.transcribe(&samples)
        }));
    }

    /// Carry out a `voxtype record cancel` trigger against whatever session is
    /// live: discard a recording (batch, eager, or streaming) or abort a
    /// transcription. The caller has already consumed the trigger file.
    #[allow(clippy::too_many_arguments)]
    async fn cancel_requested_session(
        &mut self,
        state: &mut State,
        audio_capture: &mut Option<Box<dyn AudioCapture>>,
        streaming_handle: &mut Option<StreamHandle>,
        streaming_session: &mut Option<StreamingSession>,
        streaming_chain: &mut Option<Vec<Box<dyn TextOutput>>>,
        eager_transcriber: &mut Option<Arc<dyn Transcriber>>,
    ) {
        self.cancel_requested_session_with_recovery(
            state,
            audio_capture,
            streaming_handle,
            streaming_session,
            streaming_chain,
            eager_transcriber,
            true,
        )
        .await;
    }

    #[allow(clippy::too_many_arguments)]
    async fn cancel_requested_session_with_recovery(
        &mut self,
        state: &mut State,
        audio_capture: &mut Option<Box<dyn AudioCapture>>,
        streaming_handle: &mut Option<StreamHandle>,
        streaming_session: &mut Option<StreamingSession>,
        streaming_chain: &mut Option<Vec<Box<dyn TextOutput>>>,
        eager_transcriber: &mut Option<Arc<dyn Transcriber>>,
        allow_recovery: bool,
    ) {
        self.disarm_dead_input_guard();

        if state.is_streaming() {
            tracing::info!("Recording cancelled");
            self.end_external_session(true).await;
            self.cancel_streaming_to_idle(
                state,
                audio_capture,
                streaming_handle,
                streaming_session,
                streaming_chain,
                "Recording discarded",
                allow_recovery,
            )
            .await;
            return;
        }

        if state.is_recording() {
            tracing::info!("Recording cancelled");

            self.stop_level_emitter();
            self.streaming_vad = None;

            let pre_roll_samples = std::mem::take(&mut self.current_take_pre_roll_samples);
            let (model_override, eager_samples) = match state {
                State::Recording { model_override, .. } => (model_override.clone(), Vec::new()),
                State::EagerRecording {
                    model_override,
                    accumulated_audio,
                    ..
                } => (model_override.clone(), std::mem::take(accumulated_audio)),
                _ => (None, Vec::new()),
            };

            // Stop (or park warm) recording and collect samples before
            // discarding so substantive cancels can be recovered (#1193).
            let captured_tail = if let Some(capture) = audio_capture.take() {
                self.finish_capture(capture, true).await.unwrap_or_default()
            } else {
                Vec::new()
            };
            self.restore_recording_media();

            let mut cancelled_samples = eager_samples;
            cancelled_samples.extend(captured_tail);

            let profile = self
                .recording_profile
                .clone()
                .or_else(peek_profile_override);
            let recovery_context = cancel_recovery::CancelledTakeContext {
                profile,
                model_override,
                language_override: self.recording_language.clone(),
                post_process_override: self.recording_post_process,
                output_overrides: self.snapshot_output_overrides(None),
                start_window: self.pinned_start_window.take(),
            };
            if allow_recovery {
                self.consider_buffer_cancelled_take(
                    cancelled_samples,
                    pre_roll_samples,
                    recovery_context,
                )
                .await;
            }

            // Cancel any pending model load task
            if let Some(task) = self.model_load_task.take() {
                task.abort();
            }

            // Cancel any pending eager chunk tasks
            for (_, task) in self.eager_chunk_tasks.drain(..) {
                task.abort();
            }

            if let Some(engine) = self.active_transcriber.take() {
                if state.is_eager_recording() {
                    self.history_eager_transcriber_metadata(engine.as_ref());
                } else {
                    self.history_transcriber_metadata(engine.as_ref());
                }
            } else if let Some(engine) = eager_transcriber.as_ref() {
                // Loaded does not mean this recording reached a decode.
                let loaded = engine.runtime_metadata();
                self.history_note(|pending| {
                    if let Some(model) = loaded.model {
                        pending.entry.model = model;
                    }
                    pending.entry.model_load_ms = loaded.model_load_ms;
                });
            }
            self.history_note(|pending| pending.transcribed());

            if let State::EagerRecording {
                accumulated_audio,
                chunk_results,
                chunks_sent,
                tasks_in_flight,
                ..
            } = state
            {
                accumulated_audio.clear();
                chunk_results.clear();
                *chunks_sent = 0;
                *tasks_in_flight = 0;
            }

            self.discard_recording_overrides();
            // A cancelled external-trigger session is still an ended
            // session — tell the caller and disarm tracking.
            self.end_external_session(true).await;
            *state = State::Idle;
            *eager_transcriber = None;
            self.publish_osd_outcome(osd::session::OutcomeKind::Cancelled, 0);
            self.play_feedback(SoundEvent::Cancelled);
            self.update_state("idle");

            // Run post_output_command to reset compositor submap
            if let Some(cmd) = &self.config.output.post_output_command {
                if let Err(e) =
                    output::run_post_output_hook(cmd, output::PostOutputOutcome::Cancelled).await
                {
                    tracing::warn!("{}", e);
                }
            }

            end_recording_notification(
                "Cancelled",
                "Recording discarded",
                &self.config.output.notification,
                self.config.engine,
            )
            .await;
            return;
        }

        if let State::Transcribing { audio } = state {
            tracing::info!("Transcription cancelled");

            let cancelled_samples = std::mem::take(audio);
            let pre_roll_samples = std::mem::take(&mut self.transcribing_pre_roll_samples);
            let model_override = self.transcribing_model_override.take();
            let file_target = self.streaming_recovery_file_output_path.take();

            let profile = self
                .recording_profile
                .clone()
                .or_else(peek_profile_override);
            let recovery_context = cancel_recovery::CancelledTakeContext {
                profile,
                model_override,
                language_override: self.recording_language.clone(),
                post_process_override: self.recording_post_process,
                output_overrides: self.snapshot_output_overrides(file_target.as_deref()),
                start_window: self.pinned_start_window.take(),
            };

            self.finish_recover_result("empty", 0, Some("recovery cancelled"));

            if allow_recovery {
                self.consider_buffer_cancelled_take(
                    cancelled_samples,
                    pre_roll_samples,
                    recovery_context,
                )
                .await;
            }

            // Abort the transcription task
            if let Some(task) = self.transcription_task.take() {
                task.abort();
            }
            // Drop the cloned transcriber Arc so it isn't held until the
            // next transcription.
            if let Some(engine) = self.active_transcriber.as_ref() {
                self.history_transcriber_metadata(engine.as_ref());
            }
            self.history_note(|pending| pending.transcribed());
            self.active_transcriber = None;

            self.discard_recording_overrides();
            *state = State::Idle;
            self.publish_osd_outcome(osd::session::OutcomeKind::Cancelled, 0);
            self.play_feedback(SoundEvent::Cancelled);
            self.update_state("idle");

            // Run post_output_command to reset compositor submap
            if let Some(cmd) = &self.config.output.post_output_command {
                if let Err(e) =
                    output::run_post_output_hook(cmd, output::PostOutputOutcome::Cancelled).await
                {
                    tracing::warn!("{}", e);
                }
            }

            end_recording_notification(
                "Cancelled",
                "Transcription aborted",
                &self.config.output.notification,
                self.config.engine,
            )
            .await;
        }
    }

    /// Tear down an active streaming session: signal the backend, drop
    /// capture, rewind any typed text, and reset to idle. Callers choose the
    /// feedback and notification.
    #[allow(clippy::too_many_arguments)]
    async fn teardown_streaming_to_idle(
        &mut self,
        state: &mut State,
        audio_capture: &mut Option<Box<dyn AudioCapture>>,
        streaming_handle: &mut Option<StreamHandle>,
        streaming_session: &mut Option<StreamingSession>,
        streaming_chain: &mut Option<Vec<Box<dyn TextOutput>>>,
        outcome: osd::session::OutcomeKind,
        allow_warm: bool,
    ) {
        self.teardown_streaming_to_idle_with_recovery(
            state,
            audio_capture,
            streaming_handle,
            streaming_session,
            streaming_chain,
            outcome,
            allow_warm,
            false,
        )
        .await;
    }

    #[allow(clippy::too_many_arguments)]
    async fn teardown_streaming_to_idle_with_recovery(
        &mut self,
        state: &mut State,
        audio_capture: &mut Option<Box<dyn AudioCapture>>,
        streaming_handle: &mut Option<StreamHandle>,
        streaming_session: &mut Option<StreamingSession>,
        streaming_chain: &mut Option<Vec<Box<dyn TextOutput>>>,
        outcome: osd::session::OutcomeKind,
        allow_warm: bool,
        allow_recovery: bool,
    ) {
        self.streaming_preview = None;
        if let Some(handle) = streaming_handle.take() {
            let _ = handle.cancel.send(());
            handle.task.abort();
        }
        self.cut_streaming_audio();

        let (model_override, file_output_path) = match state {
            State::Streaming {
                model_override,
                file_output_path,
                ..
            } => (model_override.clone(), file_output_path.clone()),
            _ => (None, None),
        };
        let pre_roll_samples = if audio_capture.is_some() {
            std::mem::take(&mut self.current_take_pre_roll_samples)
        } else {
            self.current_take_pre_roll_samples = 0;
            std::mem::take(&mut self.streaming_pre_roll_samples)
        };
        self.streaming_pre_roll_samples = 0;

        let cancelled_samples = if let Some(capture) = audio_capture.take() {
            self.finish_capture(capture, allow_warm)
                .await
                .unwrap_or_default()
        } else {
            std::mem::take(&mut self.streaming_recovery_audio)
        };
        self.streaming_recovery_audio.clear();
        self.streaming_stop_deadline = None;
        self.idle_stop = None;
        let recovery_file_target = self
            .streaming_recovery_file_output_path
            .take()
            .or(file_output_path);
        self.disowned_streaming_chain = None;
        // A cancelled session delivers nothing to time.
        self.streaming_stopped_at = None;

        if allow_recovery {
            let profile = self
                .recording_profile
                .clone()
                .or_else(peek_profile_override);
            let recovery_context = cancel_recovery::CancelledTakeContext {
                profile,
                model_override,
                language_override: self.recording_language.clone(),
                post_process_override: self.recording_post_process,
                output_overrides: self.snapshot_output_overrides(recovery_file_target.as_deref()),
                start_window: self.pinned_start_window.take(),
            };
            self.consider_buffer_cancelled_take(
                cancelled_samples,
                pre_roll_samples,
                recovery_context,
            )
            .await;
        }

        self.restore_recording_media();
        if let Some(chain) = streaming_chain.as_deref() {
            if let Some(session) = streaming_session.as_mut() {
                if let Err(error) = session.rewind(chain).await {
                    tracing::warn!("Streaming rewind failed: {}", error);
                }
            }
        }
        self.stop_streaming_drain_pump();
        *streaming_session = None;
        *streaming_chain = None;

        if let Some(engine) = self.active_transcriber.take() {
            self.history_transcriber_metadata(engine.as_ref());
        }
        self.history_note(|pending| pending.transcribed());

        self.discard_recording_overrides();
        // Cancelled: drop the pinned start window without re-focusing it.
        self.pinned_start_window = None;
        *state = State::Idle;
        self.publish_osd_outcome(outcome, 0);
        self.update_state("idle");
        self.disarm_dead_input_guard();
    }

    /// Cancel an active streaming session with cancellation feedback.
    #[allow(clippy::too_many_arguments)]
    async fn cancel_streaming_to_idle(
        &mut self,
        state: &mut State,
        audio_capture: &mut Option<Box<dyn AudioCapture>>,
        streaming_handle: &mut Option<StreamHandle>,
        streaming_session: &mut Option<StreamingSession>,
        streaming_chain: &mut Option<Vec<Box<dyn TextOutput>>>,
        notification_body: &str,
        allow_recovery: bool,
    ) {
        self.play_feedback(SoundEvent::Cancelled);
        self.teardown_streaming_to_idle_with_recovery(
            state,
            audio_capture,
            streaming_handle,
            streaming_session,
            streaming_chain,
            osd::session::OutcomeKind::Cancelled,
            true,
            allow_recovery,
        )
        .await;

        if let Some(cmd) = &self.config.output.post_output_command {
            if let Err(e) =
                output::run_post_output_hook(cmd, output::PostOutputOutcome::Cancelled).await
            {
                tracing::warn!("{}", e);
            }
        }

        if self.config.output.notification.on_recording_stop {
            send_notification(
                "Cancelled",
                notification_body,
                self.config.output.notification.show_engine_icon,
                self.config.engine,
                &self.config.output.notification.urgency,
            )
            .await;
        }
    }

    /// Stop a capture that delivered no audible input and explain why.
    #[allow(clippy::too_many_arguments)]
    async fn abort_recording_dead_input(
        &mut self,
        report: audio::input_guard::DeadInputReport,
        state: &mut State,
        audio_capture: &mut Option<Box<dyn AudioCapture>>,
        streaming_handle: &mut Option<StreamHandle>,
        streaming_session: &mut Option<StreamingSession>,
        streaming_chain: &mut Option<Vec<Box<dyn TextOutput>>>,
        eager_transcriber: &mut Option<Arc<dyn Transcriber>>,
    ) {
        self.end_external_session(state.is_recording()).await;
        if let Some(path) = peek_file_output_path(&self.config) {
            write_result_sidecar(&path, &TranscriptOutcome::error("Microphone silent"));
        }

        self.play_feedback(SoundEvent::Error);
        if state.is_streaming() {
            self.teardown_streaming_to_idle(
                state,
                audio_capture,
                streaming_handle,
                streaming_session,
                streaming_chain,
                osd::session::OutcomeKind::NoInput,
                false,
            )
            .await;
            // Leave the compositor submap that pre_recording_command entered,
            // as every other streaming exit does.
            if let Some(cmd) = &self.config.output.post_output_command {
                if let Err(error) =
                    output::run_post_output_hook(cmd, output::PostOutputOutcome::Error).await
                {
                    tracing::warn!(%error, "post-output hook failed");
                }
            }
        } else {
            self.stop_level_emitter();
            self.streaming_vad = None;
            if let Some(mut capture) = audio_capture.take() {
                let _ = capture.stop().await;
            }
            if let Some(task) = self.model_load_task.take() {
                task.abort();
            }
            for (_, task) in self.eager_chunk_tasks.drain(..) {
                task.abort();
            }
            if let State::EagerRecording {
                accumulated_audio,
                chunk_results,
                chunks_sent,
                tasks_in_flight,
                ..
            } = state
            {
                accumulated_audio.clear();
                chunk_results.clear();
                *chunks_sent = 0;
                *tasks_in_flight = 0;
            }
            *eager_transcriber = None;
            // A dispatched chunk stored the model here; release it so an
            // on-demand model unloads (#1217).
            self.active_transcriber = None;
            self.publish_osd_outcome(osd::session::OutcomeKind::NoInput, 0);
            self.reset_to_idle(state, output::PostOutputOutcome::Error)
                .await;
        }

        self.show_tray_error();

        notification::close_persistent().await;
        let source = audio::input_guard::source_label(&self.config.audio.device).await;
        tracing::warn!(
            source = %source,
            peak_dbfs = report.peak_dbfs,
            threshold_dbfs = report.threshold_dbfs,
            "microphone delivered no audible input; recording stopped"
        );
        notification::send_alert(
            "Microphone silent",
            &format!(
                "No sound from {} in the first {:.1} seconds. \
                 Check that the microphone is powered on and unmuted.",
                source,
                report.window_ms as f32 / 1_000.0,
            ),
        )
        .await;
    }

    /// Start a streaming-mode audio capture.
    ///
    /// Like [`start_recording_capture`] but additionally returns a receiver
    /// of audio chunks for the streaming transcription backend to consume.
    /// The OSD level emitter still runs and gets the same chunk stream
    /// (when `level_hub` is configured), so streaming and the audio-level
    /// OSD coexist without contention on the capture's mpsc.
    ///
    /// Returns `(capture, streaming_samples_rx)` on success.
    async fn start_streaming_capture(
        &mut self,
        track_silence: bool,
    ) -> std::result::Result<(Box<dyn AudioCapture>, tokio::sync::mpsc::Receiver<Vec<f32>>), ()>
    {
        let retention = streaming_capture_retention(&self.config, false);
        #[cfg(test)]
        let test_capture = self.history_test_capture.take();
        #[cfg(not(test))]
        let test_capture: Option<Box<dyn AudioCapture>> = None;

        if test_capture.is_none() {
            if let Some((capture, resumed)) = self.try_take_warm_capture(retention).await {
                self.current_take_pre_roll_samples = resumed.pre_roll.len();
                let (streaming_tx, streaming_rx) =
                    tokio::sync::mpsc::channel::<Vec<f32>>(STREAMING_TAP_CAPACITY);
                // Deliver pre-roll ahead of live chunks in ~100 ms slices so
                // streaming backends receive the onset without a burst spike.
                for slice in resumed.pre_roll.chunks(1_600) {
                    let _ = streaming_tx.try_send(slice.to_vec());
                }
                if let Some(handle) = self.level_emitter_task.take() {
                    handle.abort();
                }
                self.is_external_trigger = track_silence;
                let speech_tracker = self.new_speech_tracker(track_silence);
                self.silence_tracker = speech_tracker.clone();
                let guard = self.start_dead_input_guard();
                let sink = self.level_hub.as_ref().map(|hub| hub.frame_sink());
                self.level_emitter_task = Some(audio::levels::spawn_chunk_pump(
                    resumed.chunk_rx,
                    None,
                    sink,
                    Some(streaming_tx),
                    speech_tracker,
                    guard,
                ));
                self.capture_notices.clear();
                return Ok((capture, streaming_rx));
            }
        }

        self.current_take_pre_roll_samples = 0;
        let capture = match test_capture {
            Some(capture) => Ok(capture),
            None => audio::create_capture_with_retention(&self.config.audio, retention),
        };
        let capture_started = Instant::now();
        match capture {
            Ok(mut capture) => match capture.start().await {
                Ok(mut chunk_rx) => {
                    // Also keeps a resuming device's leading zeros out of
                    // the streaming backend.
                    let warm_chunk = self
                        .await_device_warmup(&mut chunk_rx, capture_started)
                        .await;
                    // Bounded; backed-up streaming backend drops chunks
                    // rather than back-pressuring the capture.
                    let (streaming_tx, streaming_rx) =
                        tokio::sync::mpsc::channel::<Vec<f32>>(STREAMING_TAP_CAPACITY);

                    if let Some(handle) = self.level_emitter_task.take() {
                        handle.abort();
                    }
                    self.is_external_trigger = track_silence;
                    let speech_tracker = self.new_speech_tracker(track_silence);
                    self.silence_tracker = speech_tracker.clone();
                    let guard = self.start_dead_input_guard();
                    let sink = self.level_hub.as_ref().map(|hub| hub.frame_sink());
                    // Unlike the batch path, the streaming tap IS the
                    // transcriber's audio input, and the chunk that proved
                    // the device warm may already hold the onset of speech
                    // (user talking during warm-up). The pump hands it on
                    // first so nothing is clipped.
                    self.level_emitter_task = Some(audio::levels::spawn_chunk_pump(
                        chunk_rx,
                        warm_chunk,
                        sink,
                        Some(streaming_tx),
                        speech_tracker,
                        guard,
                    ));
                    self.capture_notices.clear();
                    Ok((capture, streaming_rx))
                }
                Err(e) => {
                    tracing::error!("Failed to start audio: {}", e);
                    self.show_tray_error();
                    self.report_capture_failure(&e).await;
                    Err(())
                }
            },
            Err(e) => {
                tracing::error!("Failed to create audio capture: {}", e);
                self.show_tray_error();
                self.report_capture_failure(&e).await;
                Err(())
            }
        }
    }

    /// The profile of the current recording. Recording start, transcriber
    /// prep, post-processing, output and each streamed segment all ask, and
    /// the override file only survives the first read, so the name is kept
    /// here (#1097). A file written since (`record stop --profile`) replaces
    /// it, so a profile named only at stop still applies.
    fn recording_profile(&mut self) -> Option<String> {
        if let Some(name) = read_profile_override() {
            self.vocabularies.refresh_for_profile(Some(&name));
            self.recording_profile = Some(name);
        }
        self.recording_profile.clone()
    }

    /// Remove every per-recording override (`voxtype record start --file`,
    /// `--model`, `--profile`, `--auto-submit`, ...) when a recording is
    /// discarded or finished, and forget the profile kept from them. A normal
    /// stop, including a max-duration timeout, must leave them for the result
    /// handler, which reads them when it delivers the text.
    fn discard_recording_overrides(&mut self) {
        discard_recording_overrides_in(&Config::runtime_dir());
        self.recording_profile = None;
        self.recording_language = None;
        self.recording_post_process = None;
        self.pending_output_overrides = None;
    }

    /// Forget the profile of a recording whose capture failed to start.
    fn discard_recording_profile(&mut self) {
        cleanup_profile_override();
        self.recording_profile = None;
        self.recording_post_process = None;
        self.feedback_session_suppressed
            .store(false, std::sync::atomic::Ordering::Relaxed);
    }

    /// The terms the engine gets for the current recording: the top-level
    /// vocabulary, then its profile's.
    fn recording_vocabulary_terms(&mut self) -> Vec<String> {
        let profile = self.recording_profile();
        self.vocabularies
            .for_profile(profile.as_deref())
            .map(|vocabulary| vocabulary.terms().map(str::to_string).collect())
            .unwrap_or_default()
    }

    /// Get the model ready while the user speaks: start an on-demand load,
    /// or warm the preloaded transcriber (spawning the gpu_isolation worker).
    /// An override the active transcriber can't serve loads its own instead.
    fn prepare_for_recording(&mut self, model_override: Option<&str>) {
        self.note_activity();
        // Consume per-recording audio feedback suppression before capture
        // starts so start, error, stop, complete, and cancel cues are all
        // silenced for this recording only (#1141).
        let suppress_feedback = read_bool_override("no_feedback").unwrap_or(false);
        self.feedback_session_suppressed
            .store(suppress_feedback, std::sync::atomic::Ordering::Relaxed);
        // Consume per-recording post-process override (`--post-process` /
        // `--no-post-process`) at start so it applies only to this recording (#924).
        self.recording_post_process = read_bool_override("post_process");
        // A new recording carries only the profile its own override names.
        self.recording_profile = read_profile_override();
        self.vocabularies
            .refresh_for_profile(self.recording_profile.as_deref());
        let vocabulary = self.recording_vocabulary_terms();
        self.recording_language = read_language_override()
            .and_then(|language| self.resolve_language_override(model_override, &language));
        if let Some(language) = self.recording_language.clone() {
            self.start_override_load_with(&language.key, language.config, vocabulary);
            return;
        }
        if let Some(name) = model_override {
            if let Ok(model_catalog::OverrideRoute::Separate { engine, model }) =
                model_catalog::override_route(&self.config, name)
            {
                self.start_override_load(name, engine, &model, vocabulary);
                return;
            }
        }
        // A setup chosen for this recording is already loading its model.
        if self.setup_loading() {
            return;
        }

        if self.config.on_demand_loading() {
            // A failure left by an earlier recording belongs to that one.
            self.model_load_error = None;
            self.model_load_target = None;
            // Start model loading in background
            match self.dispatch_engine() {
                crate::config::TranscriptionEngine::Whisper => {
                    let config = self.config.whisper.clone();
                    let inference = self.config.inference.clone();
                    let config_path = self.config_path.clone();
                    let model_to_load = model_override.map(str::to_string);
                    let vocabulary = vocabulary.clone();
                    self.model_load_task = Some(tokio::task::spawn_blocking(move || {
                        let mut temp_manager =
                            ModelManager::new(&config, config_path).with_inference(&inference);
                        let transcriber = temp_manager.get_transcriber(model_to_load.as_deref())?;
                        transcriber.set_vocabulary(&vocabulary);
                        Ok(transcriber)
                    }));
                }
                crate::config::TranscriptionEngine::Parakeet
                | crate::config::TranscriptionEngine::Moonshine
                | crate::config::TranscriptionEngine::SenseVoice
                | crate::config::TranscriptionEngine::Paraformer
                | crate::config::TranscriptionEngine::Dolphin
                | crate::config::TranscriptionEngine::Omnilingual
                | crate::config::TranscriptionEngine::Cohere
                | crate::config::TranscriptionEngine::Gguf
                | crate::config::TranscriptionEngine::TinyAsr
                | crate::config::TranscriptionEngine::OpenVino
                | crate::config::TranscriptionEngine::Soniox
                | crate::config::TranscriptionEngine::Deepgram
                | crate::config::TranscriptionEngine::Xai
                | crate::config::TranscriptionEngine::AssemblyAi
                | crate::config::TranscriptionEngine::ElevenLabs
                | crate::config::TranscriptionEngine::VoxtypeCloud => {
                    let config = self.config.clone();
                    let vocabulary = vocabulary.clone();
                    self.model_load_task = Some(tokio::task::spawn_blocking(move || {
                        let transcriber: Arc<dyn Transcriber> =
                            Arc::from(crate::transcribe::create_transcriber(&config)?);
                        transcriber.set_vocabulary(&vocabulary);
                        Ok(transcriber)
                    }));
                }
            }
            tracing::debug!("Started background model loading");
        } else {
            // Prepare model (spawns subprocess for gpu_isolation mode, or
            // lazily reloads a resident local model that was unloaded after
            // `unload_after_idle_secs` of inactivity so loading overlaps with
            // recording).
            let idle_unload_active = self.config.unload_after_idle_secs() > 0;
            match self.dispatch_engine() {
                crate::config::TranscriptionEngine::Whisper
                    if !self.config.whisper.streaming
                        || self.config.sentence_streaming().is_some() =>
                {
                    let needs_idle_reload = idle_unload_active
                        && setups::has_resident_local_model(&self.config)
                        && self
                            .model_manager
                            .as_ref()
                            .is_some_and(|mm| !mm.is_model_loaded(model_override));
                    if needs_idle_reload && self.model_load_task.is_none() {
                        self.model_load_error = None;
                        let target = model_override
                            .filter(|name| {
                                self.model_manager
                                    .as_ref()
                                    .is_some_and(|mm| mm.is_model_available(name))
                            })
                            .map(str::to_string)
                            .unwrap_or_else(|| self.config.whisper.model.clone());
                        // The model that sentence mode streams from as well.
                        let shared = (self.config.sentence_streaming().is_some()
                            && target == self.config.whisper.model)
                            .then(|| self.config.clone());
                        let config = self.config.whisper.clone();
                        let inference = self.config.inference.clone();
                        let config_path = self.config_path.clone();
                        let model_to_load = target.clone();
                        let vocabulary = vocabulary.clone();
                        self.model_load_target = Some(target);
                        self.model_load_task = Some(tokio::task::spawn_blocking(move || {
                            if let Some(config) = shared {
                                let transcriber: Arc<dyn Transcriber> =
                                    Arc::from(crate::transcribe::create_transcriber(&config)?);
                                transcriber.set_vocabulary(&vocabulary);
                                return Ok(transcriber);
                            }
                            let mut temp_manager =
                                ModelManager::new(&config, config_path).with_inference(&inference);
                            let transcriber = temp_manager.get_transcriber(Some(&model_to_load))?;
                            transcriber.set_vocabulary(&vocabulary);
                            Ok(transcriber)
                        }));
                        tracing::debug!("Started background reload of idle-unloaded Whisper model");
                    } else if let Some(ref mut mm) = self.model_manager {
                        match mm.prepare_model(model_override, &vocabulary) {
                            Ok(handle) => {
                                self.whisper_prepare_task = handle;
                            }
                            Err(e) => {
                                tracing::warn!("Failed to prepare model: {}", e);
                            }
                        }
                    }
                }
                crate::config::TranscriptionEngine::Whisper
                | crate::config::TranscriptionEngine::Parakeet
                | crate::config::TranscriptionEngine::Moonshine
                | crate::config::TranscriptionEngine::SenseVoice
                | crate::config::TranscriptionEngine::Paraformer
                | crate::config::TranscriptionEngine::Dolphin
                | crate::config::TranscriptionEngine::Omnilingual
                | crate::config::TranscriptionEngine::Cohere
                | crate::config::TranscriptionEngine::Gguf
                | crate::config::TranscriptionEngine::TinyAsr
                | crate::config::TranscriptionEngine::OpenVino
                | crate::config::TranscriptionEngine::Soniox
                | crate::config::TranscriptionEngine::Deepgram
                | crate::config::TranscriptionEngine::Xai
                | crate::config::TranscriptionEngine::AssemblyAi
                | crate::config::TranscriptionEngine::ElevenLabs
                | crate::config::TranscriptionEngine::VoxtypeCloud => {
                    if let Some(ref t) = self.transcriber_preloaded {
                        let transcriber = t.clone();
                        transcriber.set_vocabulary(&vocabulary);
                        tokio::task::spawn_blocking(move || {
                            transcriber.prepare();
                        });
                    } else if idle_unload_active
                        && setups::has_resident_local_model(&self.config)
                        && self.model_load_task.is_none()
                    {
                        self.model_load_error = None;
                        self.model_load_target = None;
                        let config = self.config.clone();
                        let vocabulary = vocabulary.clone();
                        self.model_load_task = Some(tokio::task::spawn_blocking(move || {
                            let transcriber: Arc<dyn Transcriber> =
                                Arc::from(crate::transcribe::create_transcriber(&config)?);
                            transcriber.set_vocabulary(&vocabulary);
                            Ok(transcriber)
                        }));
                        tracing::debug!(
                            "Started background reload of idle-unloaded resident model"
                        );
                    }
                }
            }
        }
    }

    /// The transcriber configuration for a recording started with
    /// `record start --language`, or `None` when the language changes
    /// nothing (the engine already writes it) or cannot apply. The CLI
    /// refuses a language that cannot apply before it signals; this daemon
    /// may run with other settings than the CLI saw, so it logs and records
    /// in the configured language instead.
    fn resolve_language_override(
        &self,
        model_override: Option<&str>,
        language: &str,
    ) -> Option<LanguageOverride> {
        match model_catalog::language_override_config(&self.config, model_override, language) {
            Ok(Some(config)) => Some(LanguageOverride {
                key: format!("{} (language {language})", config.model_name()),
                config,
            }),
            Ok(None) => None,
            Err(why) => {
                tracing::warn!("Language override ignored for this recording: {why}");
                None
            }
        }
    }

    /// Reject an unusable `--model` override before recording starts, so the
    /// user hears the error now rather than after speaking.
    async fn accept_model_override(&self, model_override: Option<&str>) -> bool {
        let Some(name) = model_override else {
            return true;
        };
        match model_catalog::override_route(&self.config, name) {
            Ok(_) => true,
            Err(problem) => {
                self.report_override_problem(&problem).await;
                false
            }
        }
    }

    /// Tell the user the recording will stop soon because of the cap.
    async fn warn_recording_cap(&self, left: Duration, max_duration: Duration) {
        tracing::info!(
            "Recording reaches the {:.0}s limit in {:.0}s",
            max_duration.as_secs_f32(),
            left.as_secs_f32()
        );
        send_notification_with_lifetime(
            "Recording Limit Approaching",
            &format!(
                "Recording stops in {:.0}s (limit: audio.max_duration_secs = {}).",
                left.as_secs_f32().ceil(),
                max_duration.as_secs()
            ),
            self.config.output.notification.show_engine_icon,
            self.config.engine,
            &self.config.output.notification.urgency,
            Lifetime::Millis(5000),
        )
        .await;
    }

    /// Tell the user the recording was cut off by the cap, not by them, and
    /// how to raise it. Without this a long dictation just stopped.
    async fn notify_recording_capped(&self, max_duration: Duration) {
        send_notification_with_lifetime(
            "Recording Limit Reached",
            &format!(
                "Stopped at {}s and transcribing what was captured. To record longer: \
                 voxtype config set audio.max_duration_secs <SECS> (or --max-duration).",
                max_duration.as_secs()
            ),
            self.config.output.notification.show_engine_icon,
            self.config.engine,
            "critical",
            Lifetime::Millis(10000),
        )
        .await;
    }

    /// Audio slice to persist on a failed transcription, excluding any
    /// warm-microphone pre-roll prefix (#1191).
    fn failed_recording_audio(&self, state: &State) -> Option<Vec<f32>> {
        let State::Transcribing { audio } = state else {
            return None;
        };
        let trimmed = audio::pre_roll::strip_pre_roll(audio, self.transcribing_pre_roll_samples);
        (!trimmed.is_empty()).then(|| trimmed.to_vec())
    }

    /// Save the audio of a recording whose transcription failed, so the
    /// failure costs a retry instead of the whole dictation, and tell the
    /// user where it is and how to retry it. With `[audio]
    /// keep_failed_recordings` off nothing is written, and the notification
    /// says so instead of naming a file.
    async fn keep_failed_recording(&self, state: &State) {
        let Some(audio) = self.failed_recording_audio(state) else {
            return;
        };
        let keep = self.config.audio.keep_failed_recordings;
        let saved =
            tokio::task::spawn_blocking(move || crate::failed_recording::keep(keep, &audio))
                .await
                .map_err(anyhow::Error::from)
                .and_then(|r| r);
        match saved {
            Ok(saved) => {
                // The retry command stays up until dismissed so it can be
                // copied. With nothing to retry, the notice just times out.
                let lifetime = match &saved {
                    Some(path) => {
                        tracing::error!(
                            "Recording saved to {}. Retry with: voxtype transcribe {}",
                            path.display(),
                            path.display()
                        );
                        Lifetime::UntilClosed
                    }
                    None => {
                        tracing::info!("Recording not kept: [audio] keep_failed_recordings is off");
                        Lifetime::Millis(10000)
                    }
                };
                send_notification_with_lifetime(
                    "Transcription Failed",
                    &crate::failed_recording::notice_body(saved.as_deref()),
                    self.config.output.notification.show_engine_icon,
                    self.config.engine,
                    "critical",
                    lifetime,
                )
                .await;
            }
            Err(e) => tracing::error!("Could not save the failed recording: {}", e),
        }
    }

    /// Tell the user a recording was discarded because VAD heard no speech.
    /// Logged at info and notified (unless `on_no_speech` is off): at debug
    /// it read as a hang, since nothing else happens after the stop.
    async fn report_no_speech(&self, result: &crate::vad::VadResult) {
        tracing::info!(
            "No speech detected ({:.2}s above threshold, {:.1}% of the recording, avg rms {:.4}); \
             discarding the recording",
            result.speech_duration_secs,
            result.speech_ratio * 100.0,
            result.rms_energy
        );
        self.play_feedback(SoundEvent::Cancelled);
        if self.config.output.notification.on_no_speech {
            send_notification(
                "Voxtype: No speech detected",
                "Nothing was transcribed. If you were speaking, your microphone level may be too low.",
                self.config.output.notification.show_engine_icon,
                self.config.engine,
                &self.config.output.notification.urgency,
            )
            .await;
        }
        self.publish_osd_outcome(osd::session::OutcomeKind::NoSpeech, 0);
    }

    async fn report_override_problem(&self, problem: &str) {
        tracing::error!("Model override failed: {}", problem);
        self.play_feedback(SoundEvent::Error);
        send_notification(
            "Voxtype: Model Override Failed",
            problem,
            self.config.output.notification.show_engine_icon,
            self.config.engine,
            &self.config.output.notification.urgency,
        )
        .await;
    }

    /// Post a failure notice for ten seconds: long enough to read the fix.
    async fn post_failure_notice(&self, notice: &crate::failure_notice::Notice) {
        send_notification_with_lifetime(
            &notice.title,
            &notice.body,
            self.config.output.notification.show_engine_icon,
            self.config.engine,
            &self.config.output.notification.urgency,
            Lifetime::Millis(10_000),
        )
        .await;
    }

    /// The microphone could not be opened. The error beep alone goes
    /// through the same audio stack that may be broken, so say what failed
    /// and how to fix it, once per distinct failure.
    async fn report_capture_failure(&mut self, err: &crate::error::AudioError) {
        self.play_feedback(SoundEvent::Error);
        let device = self.config.audio.device.clone();
        if self
            .capture_notices
            .should_notify(&format!("{device}|{err}"), Instant::now())
        {
            let notice = crate::failure_notice::capture_failed(&device, err);
            self.post_failure_notice(&notice).await;
        }
    }

    /// Tell the user `[whisper] gpu_required` kept Whisper off the CPU.
    /// Other errors are left to the caller.
    async fn notify_gpu_unavailable(&self, error: &crate::error::TranscribeError, then: &str) {
        if let crate::error::TranscribeError::GpuUnavailable(reason) = error {
            send_notification(
                "Voxtype: No GPU",
                &format!("{reason}. gpu_required is set, so Whisper won't run on the CPU.{then}"),
                self.config.output.notification.show_engine_icon,
                self.config.engine,
                "critical",
            )
            .await;
        }
    }

    /// Exit instead of recording when startup found no GPU. Backends list
    /// their devices once per process (#611), so only a new process can find
    /// the GPU again; the service manager restarts the daemon.
    async fn exit_if_gpu_unavailable(&mut self) -> Result<()> {
        let Some(error) = self.gpu_unavailable.take() else {
            return Ok(());
        };
        tracing::error!("{}. Exiting so the daemon restarts and looks again.", error);
        self.play_feedback(SoundEvent::Error);
        self.notify_gpu_unavailable(&error, " Voxtype is restarting to look for it again.")
            .await;
        Err(error.into())
    }

    /// The model for this recording could not be loaded.
    async fn report_model_failure(
        &mut self,
        model_override: Option<&str>,
        err: &crate::error::TranscribeError,
    ) {
        self.play_feedback(SoundEvent::Error);
        if matches!(err, crate::error::TranscribeError::GpuUnavailable(_)) {
            self.notify_gpu_unavailable(err, "").await;
            return;
        }
        if model_override.is_none()
            && matches!(err, crate::error::TranscribeError::ModelNotFound(_))
            && self.offer_first_run_for_missing_model()
        {
            return;
        }
        let model = model_override
            .unwrap_or(self.config.model_name())
            .to_string();
        if self
            .model_notices
            .should_notify(&format!("{model}|{err}"), Instant::now())
        {
            let notice = crate::failure_notice::model_load_failed(&self.config, &model, err, false);
            self.post_failure_notice(&notice).await;
        }
    }

    /// Start building the override's transcriber in the background so it's
    /// ready by the time the recording stops.
    fn start_override_load(
        &mut self,
        name: &str,
        engine: crate::config::TranscriptionEngine,
        model: &str,
        vocabulary: Vec<String>,
    ) {
        let config = override_config(&self.config, engine, model);
        self.start_override_load_with(name, config, vocabulary);
    }

    /// [`Self::start_override_load`] for a transcriber built from `config`
    /// and cached under `name`: a `--model` override, or a `--language`
    /// one (#484).
    fn start_override_load_with(&mut self, name: &str, config: Config, vocabulary: Vec<String>) {
        if let Some((cached, transcriber)) = &self.override_cache {
            if cached == name {
                let transcriber = transcriber.clone();
                transcriber.set_vocabulary(&vocabulary);
                tokio::task::spawn_blocking(move || transcriber.prepare());
                return;
            }
        }
        if matches!(&self.override_load_task, Some((pending, _)) if pending == name) {
            return;
        }
        tracing::info!(
            "Loading {:?} model '{}' for this recording ({})",
            config.engine,
            config.model_name(),
            name
        );
        self.override_load_task = Some((
            name.to_string(),
            tokio::task::spawn_blocking(move || {
                // Never the cloud bridge: a missing override model is
                // reported, not sent to the cloud.
                let transcriber: Arc<dyn Transcriber> =
                    Arc::from(crate::transcribe::create_engine_transcriber(&config)?);
                transcriber.set_vocabulary(&vocabulary);
                transcriber.prepare();
                Ok(transcriber)
            }),
        ));
    }

    /// The override transcriber once it's loaded, without waiting for it.
    /// Eager chunking polls this during recording.
    async fn ready_override(&mut self, name: &str) -> Option<Arc<dyn Transcriber>> {
        if let Some((cached, transcriber)) = &self.override_cache {
            if cached == name {
                return Some(transcriber.clone());
            }
        }
        let finished = matches!(
            &self.override_load_task,
            Some((pending, task)) if pending == name && task.is_finished()
        );
        if !finished {
            return None;
        }
        let (_, task) = self.override_load_task.take()?;
        match task.await {
            Ok(Ok(transcriber)) => {
                self.override_cache = Some((name.to_string(), transcriber.clone()));
                Some(transcriber)
            }
            // Recording stop retries the load and reports the failure once.
            Ok(Err(e)) => {
                tracing::debug!("Override model '{}' failed to load: {}", name, e);
                None
            }
            Err(e) => {
                tracing::debug!("Override model '{}' load task panicked: {}", name, e);
                None
            }
        }
    }

    /// The transcriber for an override the active engine can't serve: the
    /// cached one, the load started at recording start, or a fresh build.
    async fn override_transcriber(
        &mut self,
        name: &str,
        engine: crate::config::TranscriptionEngine,
        model: &str,
    ) -> std::result::Result<Arc<dyn Transcriber>, ()> {
        let config = override_config(&self.config, engine, model);
        self.override_transcriber_with(name, config).await
    }

    /// [`Self::override_transcriber`] for a transcriber built from
    /// `config` and cached under `name`.
    async fn override_transcriber_with(
        &mut self,
        name: &str,
        config: Config,
    ) -> std::result::Result<Arc<dyn Transcriber>, ()> {
        let on_demand = self.config.on_demand_loading();
        if matches!(&self.override_cache, Some((cached, _)) if cached == name) {
            let (key, transcriber) = self.override_cache.take().expect("matched above");
            if !on_demand {
                self.override_cache = Some((key, transcriber.clone()));
            }
            return Ok(transcriber);
        }
        let task = match self.override_load_task.take() {
            Some((pending, task)) if pending == name => task,
            _ => tokio::task::spawn_blocking(move || {
                crate::transcribe::create_engine_transcriber(&config).map(Arc::from)
            }),
        };
        match task.await {
            Ok(Ok(transcriber)) => {
                // On-demand loading frees models after use; honor that here.
                if !on_demand {
                    self.override_cache = Some((name.to_string(), transcriber.clone()));
                }
                Ok(transcriber)
            }
            Ok(Err(e)) => {
                self.report_override_problem(&format!("Could not load model '{name}': {e}"))
                    .await;
                Err(())
            }
            Err(e) => {
                self.report_override_problem(&format!("Loading model '{name}' panicked: {e}"))
                    .await;
                Err(())
            }
        }
    }

    /// Get the transcriber for the current recording session
    ///
    /// For on-demand loading: waits for the background model load task to complete
    /// For preloaded models: returns the preloaded transcriber (Parakeet) or gets from model manager (Whisper)
    /// A `--model` override the active transcriber can't serve gets its own.
    /// The on-demand model once its background load has finished, without
    /// waiting for it. Eager chunking polls this during recording for
    /// engines other than Whisper, which have no preloaded transcriber when
    /// `on_demand_loading` is on (#1217).
    ///
    /// The loaded transcriber moves to the caller, which drops it when the
    /// recording ends, so the model is still freed after each recording. A
    /// failed load is kept in `model_load_error`, and recording stop reports
    /// it as it would have reported the task's own failure.
    /// Record recent daemon activity so `[inference] unload_after_idle_secs`
    /// only counts truly idle time (#940).
    fn note_activity(&mut self) {
        self.last_activity_at = Instant::now();
    }

    /// Whether the daemon is completely idle and safe to unload resident local
    /// models (no dictation, streaming, eager chunks, in-flight loads,
    /// pipelining, or meeting/soundcheck active).
    fn is_idle_for_model_unload(&self, state: &State) -> bool {
        let meeting_busy = self.meeting_active()
            || self.meeting_soundcheck.is_some()
            || self
                .meeting_daemon
                .as_ref()
                .is_some_and(|d| !matches!(d.state(), meeting::MeetingState::Idle));
        state.is_idle()
            && self.transcription_task.is_none()
            && self.eager_chunk_tasks.is_empty()
            && self.active_transcriber.is_none()
            && self.model_load_task.is_none()
            && self.override_load_task.is_none()
            && self.whisper_prepare_task.is_none()
            && !self.setup_loading()
            && self.standby_capture.is_none()
            && self.deferred_output.is_none()
            && !meeting_busy
    }

    /// Unload resident local models once the daemon has stayed idle for at
    /// least `unload_after_idle_secs` (#940).
    fn maybe_unload_idle_models(&mut self, state: &State) -> bool {
        self.maybe_unload_idle_models_at(state, Instant::now())
    }

    fn maybe_unload_idle_models_at(&mut self, state: &State, now: Instant) -> bool {
        let timeout_secs = self.config.unload_after_idle_secs();
        if timeout_secs == 0 || self.config.on_demand_loading() {
            return false;
        }
        if !self.is_idle_for_model_unload(state) {
            return false;
        }
        let elapsed = now.saturating_duration_since(self.last_activity_at);
        if elapsed < Duration::from_secs(timeout_secs) {
            return false;
        }

        let mut unloaded = 0usize;
        if setups::has_resident_local_model(&self.config) {
            if self.transcriber_preloaded.take().is_some() {
                unloaded += 1;
            }
            if let Some(ref mut mm) = self.model_manager {
                unloaded += mm.drop_loaded_models();
            }
        }
        if self.override_cache.take().is_some() {
            unloaded += 1;
        }
        unloaded += self.unload_idle_parked_local_models();

        if unloaded == 0 {
            return false;
        }

        release_freed_memory();
        tracing::info!(
            "Unloaded idle local model after {}s of inactivity",
            elapsed.as_secs()
        );
        true
    }

    /// Store a background-reloaded resident transcriber back into the daemon's
    /// cache (`model_manager` for non-streaming Whisper, `transcriber_preloaded`
    /// for streaming Whisper and all other engines, both for sentence mode).
    fn adopt_reloaded_transcriber(
        &mut self,
        target: Option<String>,
        transcriber: &Arc<dyn Transcriber>,
    ) {
        let sentences = self.config.sentence_streaming().is_some();
        if sentences && transcriber.as_streaming().is_some() {
            self.install_transcriber(transcriber.clone());
        } else if self.dispatch_engine() == crate::config::TranscriptionEngine::Whisper
            && (sentences || !self.config.whisper.streaming)
        {
            if let Some(ref mut mm) = self.model_manager {
                mm.adopt_model(target.as_deref(), transcriber.clone());
            }
        } else {
            self.transcriber_preloaded = Some(transcriber.clone());
        }
    }

    /// Lazily reload a resident streaming transcriber that was unloaded while
    /// idle (or is still cold-loading for a setup) so streaming mode survives
    /// `unload_after_idle_secs` without falling back to batch (#940).
    async fn reload_resident_transcriber_for_streaming(&mut self) -> Option<Arc<dyn Transcriber>> {
        let sentences = self.config.sentence_streaming().is_some();
        if self.config.on_demand_loading() || !(self.config.streaming_enabled() || sentences) {
            return None;
        }
        // Sentence mode also loads a model that failed to load at startup.
        if !sentences
            && !self.setup_loading()
            && self.model_load_task.is_none()
            && self.config.unload_after_idle_secs() == 0
        {
            return None;
        }

        let loaded = if let Some(result) = self.finish_setup_load().await {
            result
        } else if let Some(task) = self.model_load_task.take() {
            self.model_load_target = None;
            match task.await {
                Ok(result) => result,
                Err(e) => Err(crate::error::TranscribeError::InitFailed(format!(
                    "model loading panicked: {e}"
                ))),
            }
        } else {
            let config = self.config.clone();
            match tokio::task::spawn_blocking(move || {
                crate::transcribe::create_transcriber(&config).map(Arc::<dyn Transcriber>::from)
            })
            .await
            {
                Ok(result) => result,
                Err(e) => Err(crate::error::TranscribeError::InitFailed(format!(
                    "model loading panicked: {e}"
                ))),
            }
        };

        match loaded {
            Ok(transcriber) => {
                self.install_transcriber(transcriber.clone());
                self.model_load_error = None;
                self.note_recording_model_ready(None);
                Some(transcriber)
            }
            Err(e) => {
                tracing::error!("Failed to reload idle-unloaded streaming model: {}", e);
                self.model_load_error = Some(e);
                None
            }
        }
    }

    async fn ready_on_demand_model(
        &mut self,
        model_override: Option<&str>,
    ) -> Option<Arc<dyn Transcriber>> {
        if !self
            .model_load_task
            .as_ref()
            .is_some_and(|task| task.is_finished())
        {
            return None;
        }
        let task = self.model_load_task.take()?;
        let target = self.model_load_target.take();
        let failure = match task.await {
            Ok(Ok(transcriber)) => {
                tracing::debug!("Background model loaded; eager chunks can start");
                if !self.config.on_demand_loading() {
                    self.adopt_reloaded_transcriber(target, &transcriber);
                }
                self.note_recording_model_ready(model_override);
                return Some(transcriber);
            }
            Ok(Err(e)) => e,
            Err(e) => {
                crate::error::TranscribeError::InitFailed(format!("model loading panicked: {e}"))
            }
        };
        tracing::debug!("Background model failed to load: {}", failure);
        self.model_load_error = Some(failure);
        None
    }

    /// Bookkeeping for a recording whose model has loaded: the engine it
    /// records with, and clearing failure notices so the next failure is
    /// news again. Also called when eager chunking takes an on-demand load.
    fn note_recording_model_ready(&mut self, model_override: Option<&str>) {
        self.note_activity();
        self.recording_engine = self.recording_engine_and_model(model_override).0;
        self.model_notices.clear();
        if self.model_failed_at_startup && model_override.is_none() {
            // The model the startup preload could not load has loaded
            // now, so the next startup failure is news again.
            self.model_failed_at_startup = false;
            let _ = std::fs::remove_file(Config::runtime_dir().join(STARTUP_FAILURE_MARKER));
            let _ = std::fs::remove_file(
                Config::runtime_dir().join(crate::status_json::MODEL_UNAVAILABLE_FILE),
            );
        }
    }

    ///
    /// Returns Ok(transcriber) on success, Err(()) if an error occurred and caller should skip to next iteration
    /// `get_transcriber_for_recording_inner`, publishing an error outcome
    /// for the OSD when no transcriber can serve the recording.
    async fn get_transcriber_for_recording(
        &mut self,
        model_override: Option<&str>,
    ) -> std::result::Result<Arc<dyn Transcriber>, ()> {
        let result = self
            .get_transcriber_for_recording_inner(model_override)
            .await;
        if result.is_ok() {
            self.note_recording_model_ready(model_override);
        } else {
            self.publish_osd_outcome(osd::session::OutcomeKind::Error, 0);
        }
        result
    }

    async fn get_transcriber_for_recording_inner(
        &mut self,
        model_override: Option<&str>,
    ) -> std::result::Result<Arc<dyn Transcriber>, ()> {
        let vocabulary = self.recording_vocabulary_terms();
        if let Some(language) = self.recording_language.clone() {
            let transcriber = self
                .override_transcriber_with(&language.key, language.config)
                .await?;
            tracing::info!("Transcribing with {}", language.key);
            transcriber.set_vocabulary(&vocabulary);
            return Ok(transcriber);
        }
        if let Some(name) = model_override {
            match model_catalog::override_route(&self.config, name) {
                Ok(model_catalog::OverrideRoute::Separate { engine, model }) => {
                    let transcriber = self.override_transcriber(name, engine, &model).await?;
                    tracing::info!(
                        "Transcribing with override model '{}' ({:?} engine)",
                        name,
                        engine
                    );
                    transcriber.set_vocabulary(&vocabulary);
                    return Ok(transcriber);
                }
                Ok(_) => {}
                Err(problem) => {
                    self.report_override_problem(&problem).await;
                    return Err(());
                }
            }
        }
        if let Some(loaded) = self.finish_setup_load().await {
            return match loaded {
                Ok(transcriber) => {
                    transcriber.set_vocabulary(&vocabulary);
                    Ok(transcriber)
                }
                Err(e) => {
                    tracing::error!("Model loading failed: {}", e);
                    self.report_model_failure(model_override, &e).await;
                    Err(())
                }
            };
        }
        if self.config.on_demand_loading() {
            // Wait for background model load task
            if let Some(task) = self.model_load_task.take() {
                match task.await {
                    Ok(Ok(transcriber)) => {
                        tracing::info!("Model loaded successfully");
                        transcriber.set_vocabulary(&vocabulary);
                        Ok(transcriber)
                    }
                    Ok(Err(e)) => {
                        tracing::error!("Model loading failed: {}", e);
                        self.report_model_failure(model_override, &e).await;
                        Err(())
                    }
                    Err(e) => {
                        tracing::error!("Model loading task panicked: {}", e);
                        let e = crate::error::TranscribeError::InitFailed(format!(
                            "model loading panicked: {e}"
                        ));
                        self.report_model_failure(model_override, &e).await;
                        Err(())
                    }
                }
            } else if let Some(e) = self.model_load_error.take() {
                // Eager chunking took the finished load during recording.
                tracing::error!("Model loading failed: {}", e);
                self.report_model_failure(model_override, &e).await;
                Err(())
            } else {
                tracing::error!("No model loading task found");
                self.play_feedback(SoundEvent::Error);
                Err(())
            }
        } else {
            // If an idle-unloaded resident local model was reloading in the
            // background while recording, adopt it back into the resident cache
            // now so subsequent dictations stay warm (#940).
            if let Some(task) = self.model_load_task.take() {
                let target = self.model_load_target.take();
                return match task.await {
                    Ok(Ok(transcriber)) => {
                        tracing::info!("Reloaded idle local model");
                        transcriber.set_vocabulary(&vocabulary);
                        self.adopt_reloaded_transcriber(target, &transcriber);
                        Ok(transcriber)
                    }
                    Ok(Err(e)) => {
                        tracing::error!("Model loading failed: {}", e);
                        self.report_model_failure(model_override, &e).await;
                        Err(())
                    }
                    Err(e) => {
                        tracing::error!("Model loading task panicked: {}", e);
                        let e = crate::error::TranscribeError::InitFailed(format!(
                            "model loading panicked: {e}"
                        ));
                        self.report_model_failure(model_override, &e).await;
                        Err(())
                    }
                };
            }
            if let Some(e) = self.model_load_error.take() {
                tracing::error!("Model loading failed: {}", e);
                self.report_model_failure(model_override, &e).await;
                return Err(());
            }

            // Use preloaded transcriber based on engine type
            match self.dispatch_engine() {
                crate::config::TranscriptionEngine::Parakeet
                | crate::config::TranscriptionEngine::Moonshine
                | crate::config::TranscriptionEngine::SenseVoice
                | crate::config::TranscriptionEngine::Paraformer
                | crate::config::TranscriptionEngine::Dolphin
                | crate::config::TranscriptionEngine::Omnilingual
                | crate::config::TranscriptionEngine::Cohere
                | crate::config::TranscriptionEngine::Gguf
                | crate::config::TranscriptionEngine::TinyAsr
                | crate::config::TranscriptionEngine::OpenVino
                | crate::config::TranscriptionEngine::Soniox
                | crate::config::TranscriptionEngine::Deepgram
                | crate::config::TranscriptionEngine::Xai
                | crate::config::TranscriptionEngine::AssemblyAi
                | crate::config::TranscriptionEngine::ElevenLabs
                | crate::config::TranscriptionEngine::VoxtypeCloud => {
                    if let Some(t) = self.transcriber_preloaded.clone() {
                        t.set_vocabulary(&vocabulary);
                        Ok(t)
                    } else {
                        // Empty on the non-on-demand path means the panic
                        // recovery discarded a poisoned instance (#643).
                        // Re-create rather than error so one bad recording
                        // doesn't disable every one after it.
                        tracing::info!("Transcriber not loaded; creating a fresh instance");
                        let config = self.config.clone();
                        let created = tokio::task::spawn_blocking(move || {
                            crate::transcribe::create_transcriber(&config)
                        })
                        .await;
                        match created {
                            Ok(Ok(t)) => {
                                let t: Arc<dyn Transcriber> = Arc::from(t);
                                t.set_vocabulary(&vocabulary);
                                self.transcriber_preloaded = Some(t.clone());
                                Ok(t)
                            }
                            Ok(Err(e)) => {
                                tracing::error!("Failed to re-create transcriber: {}", e);
                                self.report_model_failure(model_override, &e).await;
                                Err(())
                            }
                            Err(e) => {
                                tracing::error!("Transcriber creation task panicked: {}", e);
                                let e = crate::error::TranscribeError::InitFailed(format!(
                                    "model loading panicked: {e}"
                                ));
                                self.report_model_failure(model_override, &e).await;
                                Err(())
                            }
                        }
                    }
                }
                crate::config::TranscriptionEngine::Whisper => {
                    // Wait for the gpu_isolation worker to finish preparing
                    // (model load) before we hand the transcriber to the
                    // recording stop path. Otherwise transcribe() would race
                    // with the in-flight prepare and spawn a second worker.
                    if let Some(task) = self.whisper_prepare_task.take() {
                        if let Err(e) = task.await {
                            tracing::warn!("Whisper prepare task failed: {}", e);
                        }
                    }
                    if let Some(ref mut mm) = self.model_manager {
                        match mm.get_prepared_transcriber(model_override) {
                            Ok(t) => {
                                t.set_vocabulary(&vocabulary);
                                Ok(t)
                            }
                            Err(e) => {
                                tracing::error!("Failed to get transcriber: {}", e);
                                self.report_model_failure(model_override, &e).await;
                                Err(())
                            }
                        }
                    } else {
                        tracing::error!("Model manager not initialized");
                        self.play_feedback(SoundEvent::Error);
                        Err(())
                    }
                }
            }
        }
    }

    /// The transcriber eager processing sends a recording's chunks to; it
    /// also transcribes what is left at stop. It gets the recording's
    /// vocabulary here, because the transcriber it can come from was not
    /// given one when the recording started: the cached local Whisper model,
    /// or the remote and whisper-cli transcribers it builds fresh.
    async fn select_eager_transcriber(
        &mut self,
        model_override: Option<&str>,
    ) -> Option<Arc<dyn Transcriber>> {
        let language_key = self.recording_language.as_ref().map(|l| l.key.clone());
        // One lookup, so both decisions below see the same route.
        let route = model_override.map(|name| model_catalog::override_route(&self.config, name));
        let separate_override = language_key.is_some()
            || matches!(
                route,
                Some(Ok(model_catalog::OverrideRoute::Separate { .. }))
            );
        // An override that does not resolve left the previous load in place:
        // never hand that one out.
        let override_resolves = !matches!(route, Some(Err(_)));
        let mut selected = if let Some(key) = language_key {
            // Same as a separate model: chunks wait for the transcriber in
            // this recording's language.
            self.ready_override(&key).await
        } else if separate_override {
            // Chunks wait until the override model has loaded; whatever is
            // left over is transcribed at stop.
            if let Some(name) = model_override {
                self.ready_override(name).await
            } else {
                None
            }
        } else {
            self.transcriber_preloaded.clone()
        };
        if !separate_override
            && override_resolves
            && selected.is_none()
            && (self.config.on_demand_loading() || self.model_load_task.is_some())
        {
            // Chunks wait until the background load started at recording start
            // has finished; the poll retries (#1217, #1203, #940). Works for
            // every engine (Whisper, Cohere, Parakeet, GGUF, …).
            selected = self.ready_on_demand_model(model_override).await;
        }
        if !separate_override
            && selected.is_none()
            && !self.config.on_demand_loading()
            && self.model_load_task.is_none()
            && self.dispatch_engine() == crate::config::TranscriptionEngine::Whisper
        {
            // Resident Whisper engine: get from model manager
            if let Some(ref mut mm) = self.model_manager {
                match mm.get_prepared_transcriber(model_override) {
                    Ok(t) => {
                        tracing::debug!("Created eager transcriber for chunk dispatch");
                        selected = Some(t);
                    }
                    Err(e) => {
                        tracing::warn!("Failed to create eager transcriber: {}", e);
                    }
                }
            }
        }
        if let Some(transcriber) = &selected {
            transcriber.set_vocabulary(&self.recording_vocabulary_terms());
        }
        selected
    }

    /// Update the meeting state file if configured
    fn update_meeting_state(&mut self, state_name: &str, meeting_id: Option<&str>) {
        self.note_activity();
        if let Some(ref path) = self.meeting_state_file_path {
            write_meeting_state_file(path, state_name, meeting_id);
        }
        #[cfg(target_os = "linux")]
        if let Some(tray) = &self.tray {
            tray.update_meeting(crate::tray::MeetingTrayState::from_state_name(state_name));
        }

        // Mirror into the meeting HUD snapshot. "idle" always means the
        // meeting fully ended (or none is running): reset everything so a
        // HUD connecting afterwards doesn't see a stale title/transcript
        // from the meeting that just finished.
        if state_name == "idle" {
            self.meeting_hud = meeting::MeetingHudState::idle();
            meeting::silent_track::write_status(&Config::runtime_dir(), &[]);
            meeting::speaker_names::live::write_status(&Config::runtime_dir(), None);
        } else {
            self.meeting_hud.status = state_name.to_string();
            if let Some(id) = meeting_id {
                self.meeting_hud.meeting_id = Some(id.to_string());
            }
        }
        // Read on every change, so views see an acknowledgement made from
        // anywhere by the next status at the latest.
        self.meeting_hud.recording_notice = meeting::notice::pending();

        if let Some(ref hub) = self.meeting_event_hub {
            hub.update_snapshot(&self.meeting_hud);
            hub.publish_status(state_name);
        }
    }

    /// A meeting was retitled (`voxtype meeting title`, or from the
    /// calendar), its storage already updated: bring the running meeting,
    /// its speaker names and the meeting view up to date.
    async fn apply_retitle(&mut self, retitle: meeting::retitle::Retitle) {
        let live = self
            .meeting_daemon
            .as_ref()
            .and_then(|d| d.current_meeting_id())
            .is_some_and(|id| id.to_string() == retitle.meeting_id);
        if live {
            if let Some(worker) = self.meeting_daemon.clone() {
                worker
                    .lock()
                    .await
                    .retitle(&retitle.title, retitle.url.as_deref())
                    .await;
            }
        } else {
            // Stopped since: its last save may have kept the old title.
            let storage = match self.meeting_daemon.clone() {
                Some(worker) => {
                    let daemon = worker.lock().await;
                    daemon.storage().config().clone()
                }
                None => StorageConfig {
                    storage_path: if self.config.meeting.storage_path == "auto" {
                        Config::data_dir().join("meetings")
                    } else {
                        PathBuf::from(&self.config.meeting.storage_path)
                    },
                    retain_audio: self.config.meeting.retain_audio,
                    max_meetings: 0,
                    my_name: self.config.meeting.my_name.clone(),
                },
            };
            let reapplied = Ok::<_, String>(storage).and_then(|config| {
                let storage = meeting::MeetingStorage::open(config).map_err(|e| e.to_string())?;
                let id = storage
                    .resolve_meeting_id(&retitle.meeting_id)
                    .map_err(|e| e.to_string())?;
                meeting::retitle::retitle_stored(
                    &storage,
                    &id,
                    &retitle.title,
                    retitle.url.as_deref(),
                    true,
                )
                .map_err(|e| e.to_string())
            });
            if let Err(e) = reapplied {
                tracing::debug!("Retitle of a meeting no longer running: {}", e);
            }
        }
        if self.meeting_hud.meeting_id.as_deref() == Some(retitle.meeting_id.as_str()) {
            self.meeting_hud.title = Some(retitle.title.clone());
        }
        if let Some(ref hub) = self.meeting_event_hub {
            hub.update_snapshot(&self.meeting_hud);
            hub.publish_title_changed(&retitle.meeting_id, &retitle.title);
        }
    }

    /// Ask the calendar, off the event loop, what the meeting that just
    /// started is called. A title found is stored and sent back through the
    /// retitle trigger, unless the meeting got a real title meanwhile. Any
    /// failure leaves the title as it is.
    fn title_from_calendar(
        &self,
        meeting_id: meeting::MeetingId,
        storage: StorageConfig,
        started_title: Option<String>,
    ) {
        let lookup = meeting::calendar::Lookup::current(&self.config.meeting.calendar);
        tokio::spawn(async move {
            let Some(found) = lookup.title().await else {
                return;
            };
            let source = found.source;
            let stored = tokio::task::spawn_blocking(move || {
                let storage = meeting::MeetingStorage::open(storage).map_err(|e| e.to_string())?;
                let current = storage
                    .get_meeting(&meeting_id)
                    .map_err(|e| e.to_string())?
                    .ok_or("the meeting is gone")?;
                // Retitled by hand meanwhile: that title stays.
                if current.title != started_title {
                    return Err(format!(
                        "it was titled {:?} meanwhile",
                        current.title.unwrap_or_default()
                    ));
                }
                meeting::retitle::retitle_stored(
                    &storage,
                    &meeting_id,
                    &found.title,
                    found.url.as_deref(),
                    false,
                )
                .map_err(|e| e.to_string())
            })
            .await;
            match stored {
                Ok(Ok(done)) => {
                    tracing::info!(
                        "Meeting {} titled {:?} from {}",
                        meeting_id,
                        done.title,
                        source
                    );
                    let trigger = meeting::retitle::Retitle {
                        meeting_id: meeting_id.to_string(),
                        title: done.title,
                        url: done.url,
                    };
                    if let Err(e) =
                        meeting::retitle::write_trigger(&Config::runtime_dir(), &trigger)
                    {
                        tracing::warn!("Could not hand the calendar title to the meeting: {}", e);
                    }
                }
                Ok(Err(e)) => tracing::debug!("Calendar title not used: {}", e),
                Err(e) => tracing::debug!("Calendar title not used: {}", e),
            }
        });
    }

    /// Add a processed chunk to the HUD snapshot and stream it on meeting.sock.
    fn publish_meeting_chunk(&mut self, chunk_id: u32, segments: &[meeting::TranscriptSegment]) {
        // The live view shows [meeting] my_name for "You", like the saved
        // transcript does; a display label only, never saved.
        let mut shown = meeting::Transcript {
            segments: segments.to_vec(),
            ..Default::default()
        };
        if let Some(name) = self.config.meeting.my_name.as_deref() {
            shown.apply_my_name(name);
        }
        let segments = &shown.segments[..];
        self.meeting_hud.push_segments(segments);
        self.meeting_hud.chunk_count = chunk_id + 1;
        if let Some(ref hub) = self.meeting_event_hub {
            hub.publish_segments(chunk_id, segments);
            hub.update_snapshot(&self.meeting_hud);
        }
    }

    /// Rename a speaker in the HUD snapshot and tell meeting.sock subscribers.
    fn publish_meeting_rename(&mut self, from: &str, to: &str) {
        self.meeting_hud.rename_speaker(from, to);
        if let Some(ref hub) = self.meeting_event_hub {
            hub.publish_speaker_renamed(from, to);
            hub.update_snapshot(&self.meeting_hud);
        }
    }

    /// Replace a segment in the HUD snapshot and tell meeting.sock subscribers.
    fn publish_segment_updated(&mut self, segment: &meeting::TranscriptSegment) {
        self.meeting_hud.update_segment(segment);
        if let Some(ref hub) = self.meeting_event_hub {
            hub.publish_segment_updated(segment);
            hub.update_snapshot(&self.meeting_hud);
        }
    }

    /// Dictation's loaded transcriber, when a meeting configured as `meeting`
    /// can use it instead of loading its own copy. The vocabulary the last
    /// dictation set on it is cleared: a meeting has none.
    fn resident_transcriber_for(&mut self, meeting: &Config) -> Option<Arc<dyn Transcriber>> {
        if !meeting::start::shares_dictation_transcriber(&self.config, meeting) {
            return None;
        }
        let transcriber = if self.config.engine == crate::config::TranscriptionEngine::Whisper {
            self.model_manager.as_mut()?.get_transcriber(None).ok()
        } else {
            self.transcriber_preloaded.clone()
        }?;
        transcriber.set_vocabulary(&[]);
        self.note_activity();
        Some(transcriber)
    }

    /// Drop a deleted segment from the HUD snapshot and tell meeting.sock
    /// subscribers.
    fn publish_segment_deleted(&mut self, segment_id: u32) {
        self.meeting_hud.remove_segment(segment_id);
        if let Some(ref hub) = self.meeting_event_hub {
            let meeting_id = self.meeting_hud.meeting_id.clone().unwrap_or_default();
            hub.publish_segment_deleted(&meeting_id, segment_id);
            hub.update_snapshot(&self.meeting_hud);
        }
    }

    /// Start a new meeting
    /// The meeting to carry on after a crash, if there is one ([`meeting::live`]).
    fn find_meeting_to_resume(&self) -> Option<meeting::live::ResumePlan> {
        if !self.config.meeting.enabled {
            return None;
        }
        let storage = meeting::MeetingStorage::open(meeting_storage_config(&self.config)).ok()?;
        meeting::live::find_resumable(
            &storage,
            &meeting::spool::default_dir(),
            meeting::live::unix_ms(),
        )
    }

    /// Start recording the meeting a crash interrupted again, with the
    /// engine, model and diarization it was recorded with. If that fails it
    /// is left for `voxtype meeting recover`.
    async fn resume_crashed_meeting(&mut self, plan: meeting::live::ResumePlan) {
        let storage = meeting::MeetingStorage::open(meeting_storage_config(&self.config));
        let context = storage
            .as_ref()
            .ok()
            .and_then(|s| s.get_context(&plan.meeting_id).ok())
            .unwrap_or_default();
        let options = crate::config::MeetingStartOptions {
            engine: context.engine.clone(),
            model: context.model.clone(),
            ..Default::default()
        };
        let id = plan.meeting_id;
        let title = plan.title.clone();
        tracing::warn!(
            "The previous voxtype stopped during meeting {}; carrying it on",
            id
        );
        self.meeting_resume = Some(plan);
        let result = self
            .start_meeting(title, context.diarization, options)
            .await;
        self.meeting_resume = None;
        if let Err(e) = result {
            tracing::error!("Could not carry on meeting {}: {}", id, e);
            if let Ok(storage) = storage {
                let _ = storage.interrupt_stale_meetings_except(None);
            }
            meeting::spool::discard(&meeting::spool::default_dir());
            send_notification(
                "Meeting interrupted",
                &format!(
                    "Voxtype restarted during a meeting and could not carry it on: {}. \
                     Its transcript so far is saved; finish it with: voxtype meeting recover",
                    e
                ),
                false,
                self.config.engine,
                "critical",
            )
            .await;
            self.announce_recoverable_meetings();
        }
    }

    async fn start_meeting(
        &mut self,
        title: Option<String>,
        diarization_override: Option<String>,
        options: crate::config::MeetingStartOptions,
    ) -> Result<()> {
        if self.meeting_daemon.is_some() {
            tracing::warn!("Meeting already in progress");
            return Ok(());
        }
        // Release any warm dictation microphone stream before the meeting opens
        // its own capture (#1191).
        self.teardown_warm_capture("meeting started").await;

        // The CLI checked these before writing the trigger; check again, as
        // anything can write the trigger file.
        // Meetings start from plain dictation's setup, never from the
        // profile the last dictation happened to use.
        let meeting_app_config =
            meeting::start::meeting_transcription_config(self.plain_config(), &options).map_err(
                |e| {
                    tracing::error!("Refusing to start the meeting: {}", e);
                    crate::error::VoxtypeError::Config(e)
                },
            )?;
        // A meeting carried on after a crash was announced when it began.
        let resuming = self.meeting_resume.is_some();
        let announce_clip = meeting::announce::Clip::for_meeting(&self.config.meeting, &options)
            .filter(|_| !resuming)
            .map(|clip| {
                let volume = meeting::announce::volume_for_meeting(&self.config.meeting, &options);
                (clip, volume)
            });
        let announces = announce_clip.is_some();

        // CLI override (validated against DIARIZATION_BACKENDS by clap) wins over config.
        let backend = diarization_override
            .clone()
            .unwrap_or_else(|| self.config.meeting.diarization.backend.clone());

        // Create meeting config from main config
        tracing::debug!(
            "Diarization config: enabled={}, backend={} (override={:?})",
            self.config.meeting.diarization.enabled,
            backend,
            diarization_override
        );
        let diarization_config = if self.config.meeting.diarization.enabled {
            Some(meeting::diarization::DiarizationConfig {
                enabled: true,
                backend,
                max_speakers: self.config.meeting.diarization.max_speakers,
                min_segment_ms: self.config.meeting.diarization.min_segment_ms,
                model_path: self.config.meeting.diarization.model_path.clone(),
                similarity_threshold: self.config.meeting.diarization.similarity_threshold,
                vad_window_secs: self.config.meeting.diarization.vad_window_secs,
                vad_hop_secs: self.config.meeting.diarization.vad_hop_secs,
                vad_rms_floor: self.config.meeting.diarization.vad_rms_floor,
                native: meeting::diarization::NativeDiarization::from_config(
                    &self.config.meeting.diarization,
                    self.config.meeting.retain_audio,
                ),
            })
        } else {
            None
        };

        // Captured for the HUD snapshot before `diarization_config` and
        // `title` are moved into `meeting_config` / `daemon.start()` below.
        let (diar_enabled_for_hud, diar_backend_for_hud) = match &diarization_config {
            Some(cfg) => (cfg.enabled, Some(cfg.backend.clone())),
            None => (false, None),
        };
        let title_for_hud = title.clone();

        // A title from the call window, a detection placeholder or none at
        // all gives way to the calendar's; one the user typed never does.
        let calendar_title_wanted = !resuming
            && (options.title_from_window || meeting::calendar::is_replaceable(title.as_deref()));
        let started_title = title.clone();
        let meeting_config = meeting::MeetingConfig {
            enabled: self.config.meeting.enabled,
            chunk_duration_secs: self.config.meeting.chunk_duration_secs,
            storage: StorageConfig {
                storage_path: if self.config.meeting.storage_path == "auto" {
                    Config::data_dir().join("meetings")
                } else {
                    PathBuf::from(&self.config.meeting.storage_path)
                },
                retain_audio: self.config.meeting.retain_audio,
                max_meetings: 0,
                my_name: self.config.meeting.my_name.clone(),
            },
            retain_audio: self.config.meeting.retain_audio,
            max_duration_mins: self.config.meeting.max_duration_mins,
            vad_threshold: self.config.meeting.audio.vad_threshold,
            diarization: diarization_config,
            echo_rules: (&self.config.meeting.audio).into(),
            auto_label_from_title: self.config.meeting.auto_label_from_title,
            speaker_names: self.config.meeting.speaker_names_for(&options),
        };

        let storage_for_calendar = meeting_config.storage.clone();

        // Start capturing before anything loads. Building the meeting daemon
        // loads the transcription model (a GGUF worker, seconds on a CPU) and
        // the diarizer, and `meeting start` has already returned, so anyone
        // who starts talking then lost the opening of the meeting. The
        // capture buffers what arrives meanwhile, and the first chunk holds it.
        // A sound check holds the same devices; it gives way.
        self.stop_soundcheck("meeting").await;
        let opened = meeting::soundcheck::open_capture(&self.config)
            .await
            .map_err(crate::error::VoxtypeError::Audio)?;
        let mut capture = opened.capture;
        let echo_path = opened.echo_path;
        let mut echo_canceller = opened.canceller;
        let liveness = opened.liveness;
        // Zero on the transcript's timeline: the first sample captured.
        let capture_started = std::time::Instant::now();
        if capture.has_loopback() {
            tracing::info!("Dual audio capture: mic + loopback");
        } else {
            tracing::info!("Single audio capture: mic only");
        }

        // The meeting's events, read by the event loop. Sending never
        // waits: the meeting runs on the loop's own task.
        let (tx, rx) = meeting::event_channel();
        self.meeting_event_rx = Some(rx);

        // Create meeting daemon, on dictation's loaded model when it is the
        // same one (#808: loading a second copy took most of a slow start).
        let resident = self.resident_transcriber_for(&meeting_app_config);
        match MeetingDaemon::new(meeting_config, &meeting_app_config, tx, resident) {
            Ok(mut daemon) => {
                daemon.enable_checkpoints();
                // What this meeting will be missing, told to the user in one
                // notification once it is recording.
                let mut notices: Vec<String> = Vec::new();
                if let Some(notice) = daemon.diarization_notice() {
                    if self.meeting_notices_shown.insert(notice.to_string()) {
                        notices.push(notice.to_string());
                    }
                }
                // Every meeting, not once: each one loses the remote side of
                // the conversation.
                if let Some(issue) = capture.loopback_issue() {
                    notices.push(issue.message());
                }
                // The browser's speaker events are matched to the audio by
                // wall time; the audio's zero is when capture started.
                daemon.set_capture_epoch(
                    std::time::SystemTime::now()
                        .checked_sub(capture_started.elapsed())
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs_f64() * 1000.0)
                        .unwrap_or_default(),
                );
                let started = match self.meeting_resume.take() {
                    Some(plan) => daemon.resume_from(&plan).await.map(|id| (id, Some(plan))),
                    None => daemon.start(title, options.url).await.map(|id| (id, None)),
                };
                match started {
                    Ok((meeting_id, resumed)) => {
                        let id_str = meeting_id.to_string();
                        self.meeting_hud = meeting::MeetingHudState {
                            status: "recording".to_string(),
                            meeting_id: Some(id_str.clone()),
                            title: title_for_hud,
                            started_at: Some(
                                resumed
                                    .as_ref()
                                    .map_or_else(chrono::Utc::now, |plan| plan.started_at),
                            ),
                            chunk_count: 0,
                            diarization: meeting::DiarizationInfo {
                                enabled: diar_enabled_for_hud,
                                backend: diar_backend_for_hud.and(daemon.diarization_backend()),
                            },
                            // Set once GTCRN has loaded or not, below.
                            echo_cancel: None,
                            segments: Vec::new(),
                            // Set from the notice's state in update_meeting_state.
                            recording_notice: false,
                            announcement: None,
                            announces,
                        };
                        self.update_meeting_state("recording", Some(&id_str));
                        tracing::info!("Meeting started: {}", meeting_id);
                        self.start_meeting_levels(capture.meters(), &id_str);
                        if calendar_title_wanted {
                            self.title_from_calendar(
                                meeting_id,
                                storage_for_calendar.clone(),
                                started_title.clone(),
                            );
                        }
                        self.meeting_audio_capture = Some(capture);

                        let (used, echo_notice) = self.meeting_echo_path_in_use(echo_path);
                        if let Some(notice) = echo_notice {
                            notices.push(notice);
                        }
                        self.meeting_gtcrn = used == audio::echo_cancel::EchoPath::Gtcrn;
                        self.meeting_aec_liveness = liveness;
                        self.meeting_echo_canceller = echo_canceller.take();
                        tracing::info!("Meeting {} echo handling: {}", meeting_id, used.as_str());
                        daemon.record_echo_cancel(used.as_str());
                        self.meeting_hud.echo_cancel = Some(used.as_str().to_string());
                        if let Some(ref hub) = self.meeting_event_hub {
                            hub.update_snapshot(&self.meeting_hud);
                        }

                        match MeetingWorker::spawn(daemon) {
                            Ok(worker) => self.meeting_daemon = Some(worker),
                            Err(failed) => {
                                let (e, mut daemon) = *failed;
                                tracing::error!("Cannot start the meeting worker thread: {}", e);
                                if let Some(mut capture) = self.meeting_audio_capture.take() {
                                    let _ = capture.stop().await;
                                }
                                if let Some(mut canceller) = self.meeting_echo_canceller.take() {
                                    canceller.stop();
                                }
                                self.stop_meeting_levels();
                                let _ = daemon.stop().await;
                                self.meeting_event_rx = None;
                                self.update_meeting_state("idle", None);
                                return Err(crate::error::VoxtypeError::Config(format!(
                                    "the meeting could not start its processing thread: {}",
                                    e
                                )));
                            }
                        }
                        self.meeting_mic_buffer.clear();
                        self.meeting_loopback_buffer.clear();
                        // What the crashed daemon had not transcribed goes first.
                        if let Some(ref plan) = resumed {
                            let (mic, loopback) = plan.spooled_audio();
                            self.meeting_mic_buffer = mic;
                            self.meeting_loopback_buffer = loopback;
                        }
                        // A resumed meeting's spool starts where its checkpoint
                        // left off.
                        let (mic_base, loopback_base) = resumed.as_ref().map_or((0, 0), |plan| {
                            (
                                plan.checkpoint.consumed_mic_samples,
                                plan.checkpoint.consumed_loopback_samples,
                            )
                        });
                        self.meeting_spool = match meeting::spool::Spool::create_at(
                            &meeting::spool::default_dir(),
                            &meeting_id,
                            mic_base,
                            loopback_base,
                        ) {
                            Ok(mut spool) => {
                                spool.rewrite(
                                    &self.meeting_mic_buffer,
                                    &self.meeting_loopback_buffer,
                                );
                                Some(spool)
                            }
                            Err(e) => {
                                tracing::warn!(
                                    "Cannot spool meeting audio ({}); a crash would lose up to a chunk",
                                    e
                                );
                                None
                            }
                        };
                        self.meeting_error_notified = false;
                        // One a crashed daemon left behind is not this meeting's.
                        meeting::silent_track::write_status(&Config::runtime_dir(), &[]);
                        let names_status = match self.meeting_daemon.clone() {
                            Some(worker) => worker.lock().await.speaker_names_status(),
                            None => None,
                        };
                        meeting::speaker_names::live::write_status(
                            &Config::runtime_dir(),
                            names_status.as_ref(),
                        );

                        // Play feedback
                        self.play_feedback(SoundEvent::RecordingStart);

                        // After the start cue, with capture up: the
                        // announcement goes into the call once there is one.
                        self.meeting_capture_started = Some(capture_started);
                        if let Some((clip, volume)) = announce_clip {
                            self.start_announcement(clip, volume);
                        }

                        // Degradations replace the usual "started" notice
                        // and are shown whatever on_recording_start or a
                        // visible meeting view says: the user has to act on
                        // them.
                        if let Some(ref plan) = resumed {
                            let mut body = format!(
                                "Voxtype stopped unexpectedly and picked the meeting back up. \
                                 About {} s of audio is missing; the transcript marks where.",
                                plan.gap_ms.div_ceil(1000).max(1)
                            );
                            for notice in &notices {
                                body.push_str("\n\n");
                                body.push_str(notice);
                            }
                            send_notification_with_lifetime(
                                "Meeting carried on after a restart",
                                &body,
                                false,
                                self.config.engine,
                                "normal",
                                Lifetime::Millis(15000),
                            )
                            .await;
                        } else if !notices.is_empty() {
                            send_notification_with_lifetime(
                                "Meeting started with limitations",
                                &notices.join("\n\n"),
                                false,
                                self.config.engine,
                                "normal",
                                Lifetime::Millis(15000),
                            )
                            .await;
                        } else {
                            let title = meeting::status_notice::display_title(
                                self.meeting_hud.title.as_deref(),
                                self.meeting_hud.started_at,
                            );
                            self.meeting_status_notice(
                                meeting::status_notice::MeetingNotice::Started { title },
                                self.config.output.notification.on_recording_start,
                            )
                            .await;
                        }
                    }
                    Err(e) => {
                        tracing::error!("Failed to start meeting: {}", e);
                        let _ = capture.stop().await;
                        return Err(e);
                    }
                }
            }
            Err(e) => {
                tracing::error!("Failed to create meeting daemon: {}", e);
                let _ = capture.stop().await;
                return Err(e);
            }
        }

        Ok(())
    }

    /// Publish the meeting's per-track levels on meeting.sock about ten
    /// times a second, while a client is connected. The publisher only reads
    /// the meters; the capture feeds them and never waits on it.
    fn start_meeting_levels(&mut self, meters: meeting::levels::MeetingMeters, meeting_id: &str) {
        self.stop_meeting_levels();
        let Some(hub) = self.meeting_event_hub.clone() else {
            return;
        };
        let active = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let clients = hub.clone();
        let task = tokio::spawn(meeting::levels::run_publisher(
            meters,
            Some(meeting_id.to_string()),
            active.clone(),
            move || clients.has_subscribers(),
            move |levels| hub.publish_levels(levels),
        ));
        self.meeting_levels = Some((task, active));
    }

    /// Start a sound check: the meeting's capture, opened as a meeting
    /// would, its levels on meeting.sock, nothing recorded. Asking again
    /// while one runs gives it `seconds` more.
    async fn start_soundcheck(&mut self, seconds: u64) {
        use meeting::soundcheck::SoundcheckEvent;
        if self.meeting_daemon.is_some() {
            self.publish_soundcheck(SoundcheckEvent::stopped(
                "meeting",
                Some("A meeting is recording; its levels are already on meeting.sock.".into()),
            ));
            return;
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(seconds);
        if let Some(sc) = self.meeting_soundcheck.as_mut() {
            sc.deadline = deadline;
            sc.running.seconds = Some(seconds);
            let event = sc.running.clone();
            self.publish_soundcheck(event);
            return;
        }
        match meeting::soundcheck::open_capture(&self.config).await {
            Ok(opened) => {
                let running = SoundcheckEvent::running(&opened, seconds);
                tracing::info!(
                    "Sound check for {} s: mic {}, echo path {}, loopback {}",
                    seconds,
                    opened.mic,
                    running.echo_cancel.as_deref().unwrap_or("?"),
                    opened.capture.has_loopback()
                );
                let levels = self.meeting_event_hub.clone().map(|hub| {
                    let clients = hub.clone();
                    tokio::spawn(meeting::levels::run_publisher(
                        opened.capture.meters(),
                        None,
                        Arc::new(std::sync::atomic::AtomicBool::new(true)),
                        move || clients.has_subscribers(),
                        move |l| hub.publish_levels(l),
                    ))
                });
                self.meeting_soundcheck = Some(Soundcheck {
                    opened,
                    levels,
                    deadline,
                    running: running.clone(),
                });
                self.publish_soundcheck(running);
            }
            Err(e) => {
                tracing::warn!("Sound check could not open the meeting audio: {}", e);
                self.publish_soundcheck(SoundcheckEvent::stopped("error", Some(e.to_string())));
            }
        }
    }

    /// End a running sound check, saying why.
    async fn stop_soundcheck(&mut self, reason: &str) {
        let Some(mut sc) = self.meeting_soundcheck.take() else {
            return;
        };
        if let Some(task) = sc.levels.take() {
            task.abort();
        }
        let _ = sc.opened.capture.stop().await;
        drop(sc);
        tracing::info!("Sound check ended ({})", reason);
        self.publish_soundcheck(meeting::soundcheck::SoundcheckEvent::stopped(reason, None));
    }

    /// Keep a sound check's capture from piling up audio nobody records,
    /// and end it when its time is up.
    async fn tick_soundcheck(&mut self) {
        self.note_activity();
        let Some(sc) = self.meeting_soundcheck.as_mut() else {
            return;
        };
        // Nothing records this audio; the liveness guard still watches it,
        // so the check moves off a silent canceller as a meeting would.
        let (_, moved) = sc.opened.samples(&self.config).await;
        if moved {
            let left = sc
                .deadline
                .saturating_duration_since(std::time::Instant::now());
            sc.running =
                meeting::soundcheck::SoundcheckEvent::running(&sc.opened, left.as_secs().max(1));
            let event = sc.running.clone();
            self.publish_soundcheck(event);
        }
        let Some(sc) = self.meeting_soundcheck.as_ref() else {
            return;
        };
        if std::time::Instant::now() >= sc.deadline {
            self.stop_soundcheck("done").await;
        }
    }

    fn publish_soundcheck(&self, event: meeting::soundcheck::SoundcheckEvent) {
        if let Some(hub) = &self.meeting_event_hub {
            hub.publish_soundcheck(event);
        }
    }

    fn stop_meeting_levels(&mut self) {
        if let Some((task, _)) = self.meeting_levels.take() {
            task.abort();
        }
    }

    /// Hold level events back while the meeting is paused.
    fn set_meeting_levels_active(&self, on: bool) {
        if let Some((_, active)) = &self.meeting_levels {
            active.store(on, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Run the recording announcement beside the meeting that just started.
    fn start_announcement(&mut self, clip: meeting::announce::Clip, volume: f32) {
        let runtime_dir = Config::runtime_dir();
        let _ = std::fs::remove_file(runtime_dir.join(meeting::announce::STATUS_FILE));
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        let mut runner =
            meeting::announce::Runner::new(clip, self.config.meeting.detect.clone(), runtime_dir);
        runner.volume = volume;
        self.meeting_announce_rx = Some(rx);
        self.meeting_announce_task = Some(tokio::spawn(runner.run(tx)));
    }

    /// Stop an announcement still waiting for the call or playing.
    fn end_announcement(&mut self) {
        if let Some(task) = self.meeting_announce_task.take() {
            // Dropping its players kills them, links and all.
            task.abort();
        }
        self.meeting_announce_rx = None;
        self.meeting_capture_started = None;
        let _ = std::fs::remove_file(Config::runtime_dir().join(meeting::announce::STATUS_FILE));
    }

    /// The announcement's progress: keep it out of the transcript once it
    /// plays, and tell `meeting status` and the views where it got to.
    async fn on_announcement_update(&mut self, update: meeting::announce::Update) {
        use meeting::announce::{Update, Window};
        let on_timeline = |at: std::time::Instant, started: Option<std::time::Instant>| {
            started
                .map(|s| at.saturating_duration_since(s).as_millis() as u64)
                .unwrap_or(0)
        };
        let status = match update {
            Update::Waiting => meeting::announce::Status::waiting(),
            Update::Started {
                at,
                expected,
                phrase,
            } => {
                let start_ms = on_timeline(at, self.meeting_capture_started);
                if let Some(worker) = self.meeting_daemon.clone() {
                    worker.lock().await.set_announcement(Window {
                        start_ms,
                        end_ms: start_ms + expected.as_millis() as u64,
                        phrase,
                    });
                }
                return;
            }
            Update::Finished { status, ended_at } => {
                let end_ms = on_timeline(ended_at, self.meeting_capture_started);
                if let Some(worker) = self.meeting_daemon.clone() {
                    let mut daemon = worker.lock().await;
                    if let Some(mut window) = daemon.announcement().cloned() {
                        window.end_ms = window.end_ms.max(end_ms);
                        daemon.set_announcement(window);
                    }
                }
                self.meeting_announce_rx = None;
                self.meeting_announce_task = None;
                status
            }
        };
        let path = Config::runtime_dir().join(meeting::announce::STATUS_FILE);
        if let Err(e) = std::fs::write(&path, status.to_json().to_string()) {
            tracing::warn!("Cannot write {}: {}", path.display(), e);
        }
        self.meeting_hud.announcement = Some(status.clone());
        if let Some(ref hub) = self.meeting_event_hub {
            hub.update_snapshot(&self.meeting_hud);
            hub.publish_announcement(self.meeting_hud.meeting_id.as_deref(), &status);
        }
    }

    /// Stop the current meeting
    async fn stop_meeting(&mut self) -> Result<()> {
        self.stop_meeting_levels();
        if self.meeting_daemon.is_some() {
            // Ending on purpose: a crash from here on leaves the meeting for
            // `meeting recover`, never starts it up again.
            if let Some(worker) = self.meeting_daemon.clone() {
                worker.lock().await.end_checkpoints();
            }
            if let Some(spool) = self.meeting_spool.take() {
                spool.remove();
            }
            self.end_announcement();
            // Stop audio capture and keep any samples that arrived since the last poll.
            if let Some(mut capture) = self.meeting_audio_capture.take() {
                match capture.stop().await {
                    Ok(dual_samples) => {
                        self.meeting_mic_buffer.extend(dual_samples.mic);
                        self.meeting_loopback_buffer.extend(dual_samples.loopback);
                    }
                    Err(e) => {
                        tracing::warn!("Failed to stop meeting audio cleanly: {}", e);
                    }
                }
            }
            if let Some(mut canceller) = self.meeting_echo_canceller.take() {
                canceller.stop();
            }
            self.meeting_aec_liveness = None;
            self.meeting_gtcrn = false;

            // The tail flush below is where real wall-clock time is spent
            // (transcribing the last partial chunk), yet the external state
            // previously jumped straight from "recording" to "idle" with no
            // wind-down in between. Surface "finalizing" first so a HUD (or
            // any other consumer) doesn't read the daemon as hung, or
            // disappear before the transcript is actually complete.
            let meeting_id = self
                .meeting_daemon
                .as_ref()
                .and_then(|d| d.current_meeting_id())
                .map(|id| id.to_string());
            self.update_meeting_state("finalizing", meeting_id.as_deref());

            // Flush the final partial chunk so speech near stop is not dropped,
            // and wait for the worker to finish every pair handed to it.
            self.process_buffered_meeting_audio(true).await;
            if let Some(ref worker) = self.meeting_daemon {
                worker.quiesce().await;
            }

            // The event channel is dropped below, so publish the tail chunk's
            // segments now or meeting.sock never sees them.
            let pending: Vec<MeetingEvent> = match self.meeting_event_rx.as_mut() {
                Some(rx) => std::iter::from_fn(|| rx.try_recv().ok()).collect(),
                None => Vec::new(),
            };
            for event in pending {
                match event {
                    MeetingEvent::ChunkProcessed { chunk_id, segments } => {
                        self.publish_meeting_chunk(chunk_id, &segments);
                    }
                    MeetingEvent::SpeakerRenamed { from, to } => {
                        self.publish_meeting_rename(&from, &to);
                    }
                    MeetingEvent::SegmentUpdated { segment } => {
                        self.publish_segment_updated(&segment);
                    }
                    MeetingEvent::SegmentDeleted { segment_id } => {
                        self.publish_segment_deleted(segment_id);
                    }
                    MeetingEvent::SummaryUpdated { meeting_id } => {
                        if let Some(ref hub) = self.meeting_event_hub {
                            hub.publish_summary_updated(&meeting_id.to_string());
                        }
                    }
                    MeetingEvent::PairProcessed(outcome) => {
                        self.on_pair_processed(outcome).await;
                    }
                    _ => {}
                }
            }

            // Read before "idle" resets the HUD snapshot they come from.
            let title = meeting::status_notice::display_title(
                self.meeting_hud.title.as_deref(),
                self.meeting_hud.started_at,
            );
            let elapsed = self
                .meeting_hud
                .started_at
                .and_then(|t| (chrono::Utc::now() - t).to_std().ok())
                .unwrap_or_default();

            let worker = self.meeting_daemon.take().expect("checked above");
            let stopped = match worker.shutdown().await {
                Some(mut daemon) => daemon.stop().await.map(|id| (id, daemon)),
                None => Err(crate::error::VoxtypeError::Config(
                    "the meeting was already shut down".to_string(),
                )),
            };
            match stopped {
                Ok((meeting_id, daemon)) => {
                    self.update_meeting_state("idle", None);
                    tracing::info!("Meeting stopped: {}", meeting_id);

                    // Summarize, then rewrite meeting.json and run
                    // post_meeting_command, in the background: the meeting
                    // is already saved, and a slow or failing agent or
                    // command must not hold up the daemon or the next
                    // meeting. The command runs after the summary so it
                    // sees summary.md, and the manifest lists it.
                    let summary = daemon.auto_summary(meeting_id);
                    let post = daemon.post_meeting(meeting_id);
                    let hub = self.meeting_event_hub.clone();
                    tokio::spawn(async move {
                        if let Some(job) = summary {
                            job.run(move |event| {
                                if let Some(ref hub) = hub {
                                    hub.publish_summary_event(event);
                                }
                            })
                            .await;
                        }
                        post.run().await;
                    });

                    self.play_feedback(SoundEvent::RecordingStop);

                    self.meeting_status_notice(
                        meeting::status_notice::MeetingNotice::Ended { title, elapsed },
                        self.config.output.notification.on_recording_stop,
                    )
                    .await;
                }
                Err(e) => {
                    tracing::error!("Error stopping meeting: {}", e);
                    send_notification(
                        "Meeting Error",
                        &format!("Could not stop the meeting cleanly: {}", e),
                        false,
                        self.config.engine,
                        "critical",
                    )
                    .await;
                }
            }

            self.meeting_mic_buffer.clear();
            self.meeting_loopback_buffer.clear();
            self.meeting_event_rx = None;
        }

        Ok(())
    }

    /// Post a meeting status notification, unless `[meeting]
    /// status_notifications` says not to or (in auto mode) a meeting view is
    /// already showing the same thing. Errors never come through here.
    async fn meeting_status_notice(
        &self,
        notice: meeting::status_notice::MeetingNotice,
        enabled: bool,
    ) {
        use meeting::status_notice::{should_notify, StatusMode};
        let mode = StatusMode::parse(&self.config.meeting.status_notifications);
        if !should_notify(mode, enabled, meeting::view_presence::view_visible) {
            tracing::debug!(?notice, "Meeting status notification skipped");
            return;
        }
        let (summary, body) = notice.text();
        send_notification(
            summary,
            &body,
            false,
            self.config.engine,
            &self.config.output.notification.urgency,
        )
        .await;
    }

    /// Pause the current meeting
    async fn pause_meeting(&mut self) -> Result<()> {
        if let Some(worker) = self.meeting_daemon.clone() {
            let meeting_id = {
                let mut daemon = worker.lock().await;
                daemon.pause().await?;
                daemon.current_meeting_id().map(|id| id.to_string())
            };
            self.set_meeting_levels_active(false);
            self.update_meeting_state("paused", meeting_id.as_deref());
            tracing::info!("Meeting paused");

            let title = meeting::status_notice::display_title(
                self.meeting_hud.title.as_deref(),
                self.meeting_hud.started_at,
            );
            self.meeting_status_notice(
                meeting::status_notice::MeetingNotice::Paused { title },
                self.config.output.notification.on_recording_stop,
            )
            .await;
        }
        Ok(())
    }

    /// Resume the current meeting
    async fn resume_meeting(&mut self) -> Result<()> {
        if let Some(worker) = self.meeting_daemon.clone() {
            let meeting_id = {
                let mut daemon = worker.lock().await;
                daemon.resume().await?;
                daemon.current_meeting_id().map(|id| id.to_string())
            };
            self.set_meeting_levels_active(true);
            self.update_meeting_state("recording", meeting_id.as_deref());
            tracing::info!("Meeting resumed");

            let title = meeting::status_notice::display_title(
                self.meeting_hud.title.as_deref(),
                self.meeting_hud.started_at,
            );
            self.meeting_status_notice(
                meeting::status_notice::MeetingNotice::Resumed { title },
                self.config.output.notification.on_recording_start,
            )
            .await;
        }
        Ok(())
    }

    /// Act on pending meeting file triggers. Returns whether the meeting
    /// changed state, so the audio branch can skip this tick's samples.
    ///
    /// Every trigger is consumed whether or not it applies, so a request the
    /// daemon refused cannot fire later against a different meeting.
    /// Tell meeting.sock which meetings never finished, for the recovery
    /// card: at startup, and again when `meeting recover` finished or
    /// discarded one.
    fn announce_recoverable_meetings(&self) {
        let Some(ref hub) = self.meeting_event_hub else {
            return;
        };
        let running = self
            .meeting_daemon
            .as_ref()
            .and_then(|d| d.current_meeting_id());
        match meeting::MeetingStorage::open(meeting_storage_config(&self.config)).and_then(
            |storage| {
                meeting::recover::recoverable(
                    &storage,
                    running.as_ref(),
                    self.config.meeting.chunk_duration_secs,
                )
            },
        ) {
            Ok(meetings) => {
                if !meetings.is_empty() {
                    tracing::info!("{} meeting(s) can be recovered", meetings.len());
                }
                hub.publish_recoverable(&meetings);
            }
            Err(e) => tracing::warn!("Could not list meetings to recover: {}", e),
        }
    }

    /// At startup, a desktop notification for each meeting that never
    /// finished and was not announced before, under the same
    /// `status_notifications` rule as the other meeting notices. Its Finish
    /// or Open button runs `voxtype meeting recover --finish` or
    /// `voxtype meeting view`.
    fn notify_interrupted_meetings(&self) {
        use meeting::recover::notify;
        use meeting::status_notice::{should_notify, StatusMode};
        let current = match meeting::MeetingStorage::open(meeting_storage_config(&self.config))
            .and_then(|storage| {
                meeting::recover::recoverable(
                    &storage,
                    None,
                    self.config.meeting.chunk_duration_secs,
                )
            }) {
            Ok(current) => current,
            Err(e) => {
                tracing::warn!("Could not list meetings to recover: {}", e);
                return;
            }
        };
        // Recorded as announced whether or not it shows, so a later
        // restart never brings the same meeting up again.
        let new = notify::unannounced(&notify::state_path(), &current);
        if new.is_empty() {
            return;
        }
        let mode = StatusMode::parse(&self.config.meeting.status_notifications);
        if !should_notify(mode, true, meeting::view_presence::view_visible) {
            tracing::debug!("Interrupted meeting notification skipped");
            return;
        }
        // Only Linux has the freedesktop notification action protocol. Other
        // platforms use the existing native notifier and name the recovery CLI.
        #[cfg(not(target_os = "linux"))]
        tokio::spawn(async move {
            let (summary, mut body, _) = notify::wording(&new);
            body.push_str("\nRun: voxtype meeting recover");
            crate::notification::send(&summary, &body).await;
        });
        #[cfg(target_os = "linux")]
        tokio::spawn(async move {
            let choice = match zbus::Connection::session().await {
                Ok(conn) => notify::announce(&conn, &new).await,
                Err(e) => Err(e.into()),
            };
            let choice = match choice {
                Ok(Some(choice)) => choice,
                Ok(None) => return,
                Err(e) => {
                    tracing::debug!("Interrupted meeting notification unavailable: {}", e);
                    return;
                }
            };
            let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("voxtype"));
            match std::process::Command::new(exe)
                .args(choice.args())
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
            {
                Ok(mut child) => {
                    let _ = tokio::task::spawn_blocking(move || child.wait()).await;
                }
                Err(e) => tracing::warn!("Could not run {:?}: {}", choice.args(), e),
            }
        });
    }

    async fn handle_meeting_triggers(&mut self) -> bool {
        let mut changed = false;

        let recover_trigger = Config::runtime_dir().join(meeting::recover::TRIGGER);
        if recover_trigger.exists() {
            let _ = std::fs::remove_file(&recover_trigger);
            self.announce_recoverable_meetings();
        }
        if let Some(request) = take_soundcheck_trigger() {
            match request {
                meeting::soundcheck::Request::Start { seconds } => {
                    self.start_soundcheck(seconds).await
                }
                meeting::soundcheck::Request::Stop => self.stop_soundcheck("stopped").await,
            }
        }
        self.tick_soundcheck().await;

        // `meeting notice --ack` ran: tell every view now, not at the next
        // state change.
        let ack = Config::runtime_dir().join(meeting::notice::ACK_TRIGGER);
        if ack.exists() {
            let _ = std::fs::remove_file(&ack);
            self.meeting_hud.recording_notice = meeting::notice::pending();
            if let Some(ref hub) = self.meeting_event_hub {
                hub.update_snapshot(&self.meeting_hud);
                hub.publish_status(&self.meeting_hud.status);
            }
        }

        if let Some(trigger) = check_meeting_start() {
            if !self.config.meeting.enabled {
                tracing::warn!("Meeting mode is disabled in config");
            } else if self.meeting_daemon.is_some() {
                tracing::warn!("Meeting already in progress; ignoring start request");
            } else {
                tracing::debug!("Meeting start requested via file trigger");
                if let Err(e) = self
                    .start_meeting(trigger.title, trigger.diarization, trigger.options)
                    .await
                {
                    tracing::error!("Failed to start meeting: {}", e);
                    send_notification(
                        "Meeting Error",
                        &format!("The meeting could not start: {}", e),
                        false,
                        self.config.engine,
                        "critical",
                    )
                    .await;
                }
                changed = true;
            }
            ack_meeting_start();
        }

        if check_meeting_stop() && self.meeting_daemon.is_some() {
            tracing::debug!("Meeting stop requested via file trigger");
            if let Err(e) = self.stop_meeting().await {
                tracing::error!("Failed to stop meeting: {}", e);
            }
            changed = true;
        }

        if check_meeting_pause() && self.meeting_active() {
            tracing::debug!("Meeting pause requested via file trigger");
            if let Err(e) = self.pause_meeting().await {
                tracing::error!("Failed to pause meeting: {}", e);
            }
            changed = true;
        }

        if check_meeting_edit() {
            tracing::debug!("Meeting transcript edit requested via file trigger");
            self.apply_meeting_edits().await;
        }

        if let Some(retitle) = meeting::retitle::take_trigger(&Config::runtime_dir()) {
            self.apply_retitle(retitle).await;
        }

        // A summary changed in storage (`meeting label` moved its action
        // items' owners): tell the views showing that meeting.
        if let Some(id) = take_summary_updated() {
            if let Some(ref hub) = self.meeting_event_hub {
                hub.publish_summary_updated(&id);
            }
        }

        if check_meeting_notes() {
            let notes = match self.meeting_daemon.clone() {
                Some(worker) => {
                    let daemon = worker.lock().await;
                    daemon
                        .current_meeting_id()
                        .and_then(|id| daemon.storage().load_notes(&id).ok())
                }
                None => None,
            };
            if let (Some(notes), Some(ref hub)) = (notes, &self.meeting_event_hub) {
                hub.publish_notes_updated(&notes);
            }
        }

        // `meeting import` or `meeting retranscribe` got a chunk further.
        if take_trigger(meeting::import::PROGRESS_TRIGGER) {
            if let (Some(progress), Some(ref hub)) = (
                meeting::import::read_progress(&Config::runtime_dir()),
                &self.meeting_event_hub,
            ) {
                hub.publish_import_progress(&progress);
            }
        }

        // `meeting play` started or stopped, or a playback ran to its end.
        if take_trigger(meeting::playback::TRIGGER) {
            if let Some(ref hub) = self.meeting_event_hub {
                hub.publish_playback(&meeting::playback::status(&Config::runtime_dir()));
            }
        }

        if check_meeting_resume()
            && self
                .meeting_daemon
                .as_ref()
                .is_some_and(|d| d.state().is_paused())
        {
            tracing::debug!("Meeting resume requested via file trigger");
            if let Err(e) = self.resume_meeting().await {
                tracing::error!("Failed to resume meeting: {}", e);
            }
            changed = true;
        }

        changed
    }

    /// Bring the running meeting up to date with what the user changed in
    /// its transcript (`meeting label`, `reassign`, `annotate`, `edit`,
    /// `delete-line`). The changed lines reach the views as meeting events,
    /// once the event loop is back to reading them.
    async fn apply_meeting_edits(&mut self) {
        if let Some(worker) = self.meeting_daemon.clone() {
            worker.lock().await.apply_segment_edits().await;
        }
    }

    /// Tell the user a meeting is losing transcript, once per meeting: a
    /// broken engine fails every chunk, and one notification per chunk would
    /// bury the desktop. The log keeps every occurrence.
    async fn notify_meeting_error(&mut self, error: &str) {
        if std::mem::replace(&mut self.meeting_error_notified, true) {
            return;
        }
        send_notification_with_lifetime(
            "Meeting transcription failed",
            &format!(
                "{}\n\nThe meeting is still recording, but this part is missing from the \
                 transcript. Later errors are only logged: journalctl --user -u voxtype",
                error
            ),
            false,
            self.config.engine,
            "critical",
            Lifetime::Millis(15000),
        )
        .await;
    }

    /// Check if a meeting is in progress
    fn meeting_active(&self) -> bool {
        self.meeting_daemon
            .as_ref()
            .is_some_and(|d| d.state().is_active())
    }

    /// The echo handling a meeting gets for `path`, loading GTCRN when it
    /// is the one: none if its model is missing or this build lacks it.
    /// The second value says why GTCRN is off, the first time it is.
    fn meeting_echo_path_in_use(
        &mut self,
        path: audio::echo_cancel::EchoPath,
    ) -> (audio::echo_cancel::EchoPath, Option<String>) {
        // Why GTCRN was wanted but is off, once per daemon run: the model
        // stays missing until the user fetches it.
        let mut notice: Option<String> = None;

        // Load GTCRN speech enhancer for echo cancellation
        if self.speech_enhancer.is_none() && path == audio::echo_cancel::EchoPath::Gtcrn {
            let model_path = Config::models_dir().join(audio::echo_cancel::GTCRN_MODEL_FILE);
            if model_path.exists() {
                match audio::enhance::GtcrnEnhancer::load(&model_path) {
                    Ok(enhancer) => {
                        self.speech_enhancer = Some(std::sync::Arc::new(enhancer));
                        tracing::info!(
                            "GTCRN speech enhancer loaded for meeting echo cancellation"
                        );
                    }
                    Err(e) => {
                        tracing::warn!("Failed to load GTCRN enhancer, continuing without: {}", e);
                        notice = Some(format!(
                            "Echo cancellation is off: the GTCRN model failed to load ({}). \
                             Delete it and download it again with: {}",
                            e,
                            crate::setup::model::gtcrn_download_command()
                        ));
                    }
                }
            } else {
                tracing::warn!(
                    "GTCRN model not found at {:?}, skipping speech enhancement",
                    model_path
                );
                notice = Some(format!(
                    "Echo cancellation is off: the GTCRN model is missing. Download it \
                     with: {} (or set [meeting.audio] echo_cancel = \"disabled\")",
                    crate::setup::model::gtcrn_download_command()
                ));
            }
        }
        let notice = notice.filter(|n| self.meeting_notices_shown.insert(n.clone()));

        let gtcrn_loaded = self.speech_enhancer.is_some();
        (path.effective(gtcrn_loaded), notice)
    }

    /// A track of the meeting has sound but no lines, or got its lines
    /// back. `meeting status` always follows it. The first time a track
    /// goes missing in a meeting, the meeting views get it as an error and
    /// the user a notification, once per track however long it lasts.
    async fn on_track_changes(&mut self, outcome: meeting::worker::PairOutcome) {
        use meeting::silent_track::{self, Change};
        if self.meeting_daemon.is_none() {
            return;
        }
        silent_track::write_status(&Config::runtime_dir(), &outcome.silent_tracks);
        let audio_kept = outcome.keeps_audio;
        let meeting_id = outcome.meeting_id.map(|id| id.to_string());
        let changes = outcome.track_changes;
        // Both sides raised by the same pair go out together: voxtype's
        // notifications share a slot, and the views' banner holds one error.
        let announced: Vec<silent_track::SilentTrack> = changes
            .into_iter()
            .filter_map(|change| match change {
                Change::Raised {
                    track,
                    announce: true,
                } => Some(track),
                _ => None,
            })
            .collect();
        let Some((title, body)) =
            silent_track::notification(&announced, audio_kept, meeting_id.as_deref())
        else {
            return;
        };
        if let Some(ref hub) = self.meeting_event_hub {
            hub.publish_track_notice(&announced);
        }
        // Whatever `[meeting] status_notifications` says and whether or not
        // a meeting view is on screen, like the other meeting errors: this
        // is transcript being lost, and a view minimized to its pill shows
        // no banner.
        send_notification_with_lifetime(
            title,
            &body,
            false,
            self.config.engine,
            "normal",
            Lifetime::Millis(15000),
        )
        .await;
    }

    /// The echo canceller has delivered only digital silence since the
    /// meeting started: it is not hearing the mic, and every line of yours
    /// would be lost. Record the mic directly instead, with GTCRN, as a
    /// meeting does when the canceller cannot start.
    async fn leave_silent_echo_canceller(&mut self) {
        let rms = self
            .meeting_aec_liveness
            .take()
            .map(|check| check.rms())
            .unwrap_or_default();
        let Some(capture) = self.meeting_audio_capture.as_mut() else {
            return;
        };
        let Some(rest) = meeting::soundcheck::leave_silent_canceller(
            &self.config,
            capture,
            &mut self.meeting_echo_canceller,
            rms,
        )
        .await
        else {
            return;
        };
        self.meeting_samples_arrived(rest.mic, rest.loopback);
        let (used, echo_notice) =
            self.meeting_echo_path_in_use(audio::echo_cancel::EchoPath::Gtcrn);
        if let Some(notice) = echo_notice {
            send_notification_with_lifetime(
                "Meeting continues with limitations",
                &notice,
                false,
                self.config.engine,
                "normal",
                Lifetime::Millis(15000),
            )
            .await;
        }
        self.meeting_gtcrn = used == audio::echo_cancel::EchoPath::Gtcrn;
        tracing::info!("Meeting echo handling: {}", used.as_str());
        if let Some(worker) = self.meeting_daemon.clone() {
            worker.lock().await.record_echo_cancel(used.as_str());
        }
        self.meeting_hud.echo_cancel = Some(used.as_str().to_string());
        if let Some(ref hub) = self.meeting_event_hub {
            hub.update_snapshot(&self.meeting_hud);
        }
    }

    /// Meeting audio the capture delivered: buffer it until a chunk is
    /// whole, and spool it until the worker has transcribed it.
    fn meeting_samples_arrived(&mut self, mic: Vec<f32>, loopback: Vec<f32>) {
        if let Some(ref mut spool) = self.meeting_spool {
            spool.append(&mic, &loopback);
        }
        self.meeting_mic_buffer.extend(mic);
        self.meeting_loopback_buffer.extend(loopback);
    }

    /// Get the chunk duration for meeting mode
    fn meeting_chunk_samples(&self) -> usize {
        // 16kHz sample rate * chunk duration in seconds
        16000 * self.config.meeting.chunk_duration_secs as usize
    }

    /// A pair of chunks for the meeting worker, with the mic cleanup the
    /// meeting uses as the pair is cut.
    fn meeting_pair(&self, mic: Vec<f32>, loopback: Vec<f32>) -> MeetingPair {
        let enhancer = self
            .speech_enhancer
            .clone()
            .filter(|_| self.meeting_gtcrn)
            .map(|enhancer| -> meeting::worker::Enhancer {
                Arc::new(move |samples: &[f32]| enhancer.enhance(samples))
            });
        MeetingPair {
            mic,
            loopback,
            enhancer,
        }
    }

    /// The worker finished a pair: tell the user what it lost.
    async fn on_pair_processed(&mut self, outcome: meeting::worker::PairOutcome) {
        // Transcribed and checkpointed: the spool no longer needs it.
        if let Some(ref mut spool) = self.meeting_spool {
            spool.drop_front(outcome.mic_samples, outcome.loopback_samples);
        }
        if let Some(ref names) = outcome.speaker_names_status {
            meeting::speaker_names::live::write_status(&Config::runtime_dir(), names.as_ref());
        }
        if let Some(ref error) = outcome.error {
            self.notify_meeting_error(error).await;
        }
        if let Some(ref backend) = outcome.diarization_backend {
            tracing::info!("Meeting diarization is now {}", backend);
            self.meeting_hud.diarization.backend = Some(backend.clone());
            if let Some(ref hub) = self.meeting_event_hub {
                hub.update_snapshot(&self.meeting_hud);
            }
        }
        for note in &outcome.diarization_notes {
            if self.meeting_notices_shown.insert(note.clone()) {
                send_notification_with_lifetime(
                    "Meeting speakers",
                    note,
                    false,
                    self.config.engine,
                    "normal",
                    Lifetime::Millis(15000),
                )
                .await;
            }
        }
        if !outcome.track_changes.is_empty() {
            self.on_track_changes(outcome).await;
        }
    }

    /// Cut whole chunks off the meeting buffers and hand them to the
    /// worker. While it has [`meeting::worker::MAX_PENDING_PAIRS`] pending,
    /// the audio stays buffered for a later tick. `include_tail` hands over
    /// whatever is left too, waiting for room, as a stopping meeting must.
    async fn process_buffered_meeting_audio(&mut self, include_tail: bool) {
        let Some(worker) = self.meeting_daemon.clone() else {
            return;
        };
        let chunk_samples = self.meeting_chunk_samples();

        while self.meeting_mic_buffer.len() >= chunk_samples {
            if !include_tail && worker.pending() >= meeting::worker::MAX_PENDING_PAIRS {
                tracing::debug!(
                    buffered_samples = self.meeting_mic_buffer.len(),
                    "Meeting worker is behind; keeping audio buffered"
                );
                return;
            }
            let cut = meeting::chunk::chunk_cut_point(
                &self.meeting_mic_buffer,
                &self.meeting_loopback_buffer,
                chunk_samples,
                16000,
                self.config.meeting.audio.vad_threshold,
            );
            let mic_chunk: Vec<f32> = self.meeting_mic_buffer.drain(..cut).collect();
            let loopback_len = self.meeting_loopback_buffer.len().min(cut);
            let loopback_chunk: Vec<f32> =
                self.meeting_loopback_buffer.drain(..loopback_len).collect();
            // The spool keeps the pair until the worker has transcribed and
            // checkpointed it: see `on_pair_processed`.
            let pair = self.meeting_pair(mic_chunk, loopback_chunk);
            if include_tail {
                worker.submit(pair).await;
            } else if worker.try_submit(pair).is_err() {
                tracing::error!("Meeting worker has stopped; a chunk of audio was not transcribed");
            }
        }

        if include_tail {
            let mic_tail = std::mem::take(&mut self.meeting_mic_buffer);
            let loopback_tail = std::mem::take(&mut self.meeting_loopback_buffer);
            if !mic_tail.is_empty() || !loopback_tail.is_empty() {
                tracing::debug!(
                    mic_samples = mic_tail.len(),
                    loopback_samples = loopback_tail.len(),
                    "Processing final meeting audio tail"
                );
                let pair = self.meeting_pair(mic_tail, loopback_tail);
                worker.submit(pair).await;
            }
        }
    }

    /// Tell a waiting file-mode client that this recording produced nothing.
    ///
    /// Only fires when the transcript would have gone to a file; interactive
    /// output modes have the OSD and sounds to say the same thing.
    fn publish_empty_outcome(&self) {
        if let Some(path) = peek_file_output_path(&self.config) {
            write_result_sidecar(&path, &TranscriptOutcome::empty());
        }
    }

    /// Snapshot the currently focused window when recording starts, so text
    /// output can hand focus back to it (`output.return_to_start_window`) or
    /// verify the original Hyprland window before pasting
    /// (`output.hyprland_require_original_window`).
    ///
    /// Inactive (and cheap) when both config flags are off. When the session
    /// has no supported focused-window mechanism (GNOME/KDE Wayland, a TTY),
    /// this logs at debug level and leaves the pin empty.
    async fn pin_start_window(&mut self) {
        self.pinned_start_window = None;
        if !self.config.output.return_to_start_window
            && !self.config.output.hyprland_require_original_window
        {
            return;
        }
        match output::focus::PinnedWindow::capture().await {
            Some(window) => {
                tracing::info!("Pinned start window: {}", window.describe());
                self.pinned_start_window = Some(window);
            }
            None => {
                tracing::debug!(
                    "start window capture unavailable for this session; \
                     return_to_start_window stays inactive and guarded Hyprland paste \
                     will fall back to clipboard"
                );
            }
        }
    }

    async fn refocus_pinned_window(&self, window: &output::focus::PinnedWindow) {
        let describe = window.describe();
        if window.refocus().await {
            tracing::info!("Restored focus to start window: {describe}");
        } else {
            tracing::debug!("Could not restore focus to start window: {describe}");
        }
        let delay = self.config.output.focus_restore_delay_ms;
        if delay > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(u64::from(delay))).await;
        }
    }

    /// Re-focus the window pinned at recording start, if `return_to_start_window`
    /// is enabled, and wait for the configured settle delay so the window manager
    /// and target application process the focus change before text is delivered.
    ///
    /// Consumes the pin: once called (or once a cancel path clears it), a
    /// later failure can never re-focus a stale window. When only
    /// `hyprland_require_original_window` is enabled, never changes focus.
    async fn restore_start_window(&mut self) {
        let Some(window) = self.pinned_start_window.take() else {
            return;
        };
        if !self.config.output.return_to_start_window {
            return;
        }
        self.refocus_pinned_window(&window).await;
    }

    /// Reset state to idle and run post_output_command to reset compositor submap
    /// Call this when exiting from recording/transcribing without normal output flow
    async fn reset_to_idle(&mut self, state: &mut State, outcome: output::PostOutputOutcome) {
        self.disarm_dead_input_guard();

        // Drop any on-demand model load started for this cycle that was never
        // taken for transcription (too short, no speech, capture error), so
        // its finished JoinHandle does not keep the model resident while idle (#796).
        self.model_load_task = None;
        self.model_load_target = None;
        self.dictation_timing = None;
        if self.standby_capture.is_none() {
            self.streaming_vad = None;
        }
        self.note_activity();

        self.discard_recording_overrides();
        // The recording is over and no output will be delivered; drop the
        // pinned start window without re-focusing it.
        self.pinned_start_window = None;
        self.restore_recording_media();
        self.streaming_recovery_file_output_path = None;

        *state = State::Idle;
        self.update_state("idle");

        // Run post_output_command to reset compositor submap
        if let Some(cmd) = &self.config.output.post_output_command {
            if let Err(e) = output::run_post_output_hook(cmd, outcome).await {
                tracing::warn!("{}", e);
            }
        }
        output::deferred_notice::flush().await;
    }

    /// End an eager recording whose chunks and tail produced no text.
    async fn finish_empty_eager_recording(&mut self, state: &mut State) {
        self.release_empty_eager_recording();
        self.reset_to_idle(state, output::PostOutputOutcome::Empty)
            .await;
    }

    /// `finish_eager_recording` stored the transcriber in
    /// `active_transcriber`; releasing it lets an on-demand model unload
    /// instead of staying loaded until the next recording (#1217).
    fn release_empty_eager_recording(&mut self) {
        self.active_transcriber = None;
        self.publish_osd_outcome(osd::session::OutcomeKind::Empty, 0);
    }

    /// Spawn a transcription task for a single chunk (eager processing)
    fn spawn_chunk_transcription(
        &mut self,
        chunk_index: usize,
        chunk_audio: Vec<f32>,
        transcriber: Arc<dyn Transcriber>,
    ) {
        self.active_transcriber = Some(transcriber.clone());
        self.history_note(|pending| pending.transcribing(0));
        tracing::debug!(
            "Spawning eager transcription for chunk {} ({:.1}s)",
            chunk_index,
            chunk_audio.len() as f32 / 16000.0
        );

        // A chunk with no speech is skipped rather than transcribed: engines
        // like Whisper invent text for silence, and a silent chunk mid-way
        // through a recording would otherwise land in the output.
        let vad = self.vad.clone();
        let decoded = self.eager_decoded.clone();
        let task = tokio::task::spawn_blocking(move || {
            if let Some(vad) = vad {
                match vad.detect(&chunk_audio) {
                    Ok(result) if !result.has_speech => {
                        tracing::debug!("Chunk {} has no speech, skipping", chunk_index);
                        return Ok(String::new());
                    }
                    Ok(_) => {}
                    Err(e) => tracing::warn!("VAD failed on chunk {}: {}", chunk_index, e),
                }
            }
            let result = transcriber.transcribe(&chunk_audio);
            decoded.store(true, std::sync::atomic::Ordering::Release);
            result
        });

        self.eager_chunk_tasks.push((chunk_index, task));
    }

    /// Check for any ready chunks in accumulated audio and spawn transcription tasks
    /// Returns the number of new chunks spawned
    fn process_eager_chunks(
        &mut self,
        accumulated_audio: &[f32],
        chunks_sent: &mut usize,
        tasks_in_flight: &mut usize,
        transcriber: &Arc<dyn Transcriber>,
    ) -> usize {
        let eager_config = EagerConfig::from_config(&self.config);
        let boundaries = eager::chunk_boundaries(accumulated_audio, &eager_config);

        let mut spawned = 0;
        while let Some((start, end)) = eager::chunk_range(&boundaries, *chunks_sent) {
            let chunk_audio = accumulated_audio[start..end].to_vec();
            self.spawn_chunk_transcription(*chunks_sent, chunk_audio, transcriber.clone());
            *chunks_sent += 1;
            *tasks_in_flight += 1;
            spawned += 1;
        }

        spawned
    }

    /// Poll for completed chunk transcription tasks and collect results
    /// Returns any completed results
    async fn poll_chunk_tasks(&mut self) -> Vec<ChunkResult> {
        let mut completed = Vec::new();
        let mut remaining_tasks = Vec::new();
        let mut failure = None;

        for (chunk_index, task) in self.eager_chunk_tasks.drain(..) {
            if task.is_finished() {
                // Task is finished, await will complete immediately
                match task.await {
                    Ok(Ok(text)) => {
                        tracing::debug!("Chunk {} completed: {:?}", chunk_index, text);
                        completed.push(ChunkResult { text, chunk_index });
                    }
                    Ok(Err(e)) => {
                        tracing::warn!("Chunk {} transcription failed: {}", chunk_index, e);
                        // Add empty result to maintain ordering
                        failure = Some(e.to_string());
                        completed.push(ChunkResult {
                            text: String::new(),
                            chunk_index,
                        });
                    }
                    Err(e) => {
                        tracing::warn!("Chunk {} task panicked: {}", chunk_index, e);
                        failure = Some(e.to_string());
                        completed.push(ChunkResult {
                            text: String::new(),
                            chunk_index,
                        });
                    }
                }
            } else {
                remaining_tasks.push((chunk_index, task));
            }
        }

        self.eager_chunk_tasks = remaining_tasks;
        if let Some(error) = failure {
            self.history_note(|pending| {
                pending.outcome(crate::history::Outcome::TranscriptionFailed, Some(error))
            });
        }
        completed
    }

    /// Wait for all remaining chunk tasks to complete
    async fn wait_for_chunk_tasks(&mut self) -> Vec<ChunkResult> {
        let mut results = Vec::new();
        let mut failure = None;

        for (chunk_index, task) in self.eager_chunk_tasks.drain(..) {
            match task.await {
                Ok(Ok(text)) => {
                    tracing::debug!("Chunk {} completed (waited): {:?}", chunk_index, text);
                    results.push(ChunkResult { text, chunk_index });
                }
                Ok(Err(e)) => {
                    tracing::warn!("Chunk {} transcription failed: {}", chunk_index, e);
                    failure = Some(e.to_string());
                    results.push(ChunkResult {
                        text: String::new(),
                        chunk_index,
                    });
                }
                Err(e) => {
                    if e.is_cancelled() {
                        tracing::debug!("Chunk {} task was cancelled", chunk_index);
                    } else {
                        tracing::warn!("Chunk {} task panicked: {}", chunk_index, e);
                    }
                    failure = Some(e.to_string());
                    results.push(ChunkResult {
                        text: String::new(),
                        chunk_index,
                    });
                }
            }
        }

        if let Some(error) = failure {
            self.history_note(|pending| {
                pending.outcome(crate::history::Outcome::TranscriptionFailed, Some(error))
            });
        }
        results
    }

    /// Finish eager recording: wait for all chunks, transcribe tail, combine results
    async fn finish_eager_recording(
        &mut self,
        state: &mut State,
        transcriber: Arc<dyn Transcriber>,
    ) -> Option<String> {
        // Extract state data
        let (accumulated_audio, mut chunk_results) = match state {
            State::EagerRecording {
                accumulated_audio,
                chunk_results,
                ..
            } => (accumulated_audio.clone(), chunk_results.clone()),
            _ => return None,
        };

        let audio_duration = accumulated_audio.len() as f32 / 16000.0;
        self.dictation_timing = Some(DictationTiming {
            audio_secs: audio_duration,
            speech_secs: None,
        });
        self.active_transcriber = Some(transcriber.clone());
        self.history_note(|p| p.transcribing(accumulated_audio.len()));
        tracing::info!(
            "Finishing eager recording: {:.1}s of audio, {} chunks already transcribed",
            audio_duration,
            chunk_results.len()
        );

        // Whole-recording VAD, the same gate the batch path applies. It runs
        // alongside the in-flight chunks and the tail so it adds no wait.
        let vad_task = self.vad.clone().map(|vad| {
            let audio = accumulated_audio.clone();
            tokio::task::spawn_blocking(move || vad.detect(&audio))
        });

        // Wait for any in-flight chunk tasks
        let mut waited_results = self.wait_for_chunk_tasks().await;
        chunk_results.append(&mut waited_results);

        // Transcribe the tail (audio after last complete chunk). Chunk
        // boundaries depend only on the audio before them, so recomputing
        // them over the final audio reproduces the bounds of every chunk sent.
        let eager_config = EagerConfig::from_config(&self.config);
        let boundaries = eager::chunk_boundaries(&accumulated_audio, &eager_config);
        let chunks_sent = chunk_results
            .iter()
            .map(|r| r.chunk_index)
            .max()
            .map(|i| i + 1)
            .unwrap_or(0);
        let tail_start = eager::tail_start(&boundaries, chunks_sent);

        // A meeting that took dictation's model while the chunks ran cleared
        // its vocabulary; the tail is this recording's.
        let tail_vocabulary = self.recording_vocabulary_terms();
        let tail_task = (accumulated_audio.len().saturating_sub(tail_start) >= 4800).then(|| {
            let tail_audio = accumulated_audio[tail_start..].to_vec();
            tracing::debug!(
                "Transcribing tail audio: {:.1}s (from sample {})",
                tail_audio.len() as f32 / 16000.0,
                tail_start
            );
            let tail_transcriber = transcriber.clone();
            tail_transcriber.set_vocabulary(&tail_vocabulary);
            let decoded = self.eager_decoded.clone();
            tokio::task::spawn_blocking(move || {
                let result = tail_transcriber.transcribe(&tail_audio);
                decoded.store(true, std::sync::atomic::Ordering::Release);
                result
            })
        });

        if let Some(task) = vad_task {
            match task.await {
                Ok(Ok(result)) if !result.has_speech => {
                    if let Some(task) = tail_task {
                        task.abort();
                    }
                    self.report_no_speech(&result).await;
                    self.history_eager_transcriber_metadata(transcriber.as_ref());
                    self.history_note(|pending| pending.transcribed());
                    self.publish_empty_outcome();
                    return None;
                }
                Ok(Ok(result)) => {
                    if let Some(timing) = self.dictation_timing.as_mut() {
                        timing.speech_secs = Some(result.speech_duration_secs);
                    }
                }
                Ok(Err(e)) => tracing::warn!("VAD failed, proceeding anyway: {}", e),
                Err(e) => tracing::warn!("VAD task failed, proceeding anyway: {}", e),
            }
        }

        if let Some(task) = tail_task {
            match task.await {
                Ok(Ok(text)) => {
                    tracing::debug!("Tail transcription: {:?}", text);
                    chunk_results.push(ChunkResult {
                        text,
                        chunk_index: chunks_sent,
                    });
                }
                Ok(Err(e)) => {
                    tracing::warn!("Tail transcription failed: {}", e);
                    self.history_note(|pending| {
                        pending.outcome(
                            crate::history::Outcome::TranscriptionFailed,
                            Some(e.to_string()),
                        )
                    });
                }
                Err(e) => {
                    tracing::warn!("Tail transcription task panicked: {}", e);
                    self.history_note(|pending| {
                        pending.outcome(
                            crate::history::Outcome::TranscriptionFailed,
                            Some(e.to_string()),
                        )
                    });
                }
            }
        }

        // Combine all chunk results
        self.history_eager_transcriber_metadata(transcriber.as_ref());
        self.history_note(|pending| pending.transcribed());
        let chunk_count = chunk_results.len();
        let combined = eager::combine_chunk_results(chunk_results);
        // The words themselves only at debug: see the "Transcribed" line.
        tracing::info!(
            "Combined eager transcription: {} chars from {} chunk(s)",
            combined.chars().count(),
            chunk_count
        );
        tracing::debug!("Combined eager transcription: {:?}", combined);

        if combined.is_empty() {
            None
        } else {
            Some(combined)
        }
    }

    /// Whether to keep the microphone open while a push-to-talk dictation
    /// transcribes, ready for the next press.
    fn pipelines_dictation(&self) -> bool {
        self.config.hotkey.enabled && self.config.hotkey.mode == ActivationMode::PushToTalk
    }

    async fn stop_standby_capture(&mut self) {
        if let Some(mut capture) = self.standby_capture.take() {
            tracing::debug!("Closing the standby capture");
            let _ = capture.stop().await;
            self.stop_level_emitter();
            self.streaming_vad = None;
        }
    }

    /// Output a dictation that was held back while the hotkey was down.
    async fn flush_deferred_output(&mut self) {
        let Some(deferred) = self.deferred_output.take() else {
            return;
        };
        tracing::info!("Hotkey released; outputting the held-back dictation");
        // Its history entry stands in for the recording's in progress while
        // it is delivered.
        let current = self.history_swap(deferred.history);
        self.deliver_dictation(
            &deferred.config,
            &deferred.text,
            &deferred.original,
            false,
            deferred.start_window,
        )
        .await;
        if let Some(finished) = self.history_swap(current) {
            self.history_commit_pending(finished);
        }
    }

    /// Type or paste a finished dictation and record how it went. `osd` is
    /// false for a dictation held back while the next one records, whose
    /// outcome would land on the new recording's OSD.
    async fn deliver_dictation(
        &mut self,
        output_config: &crate::config::OutputConfig,
        final_text: &str,
        original: &str,
        osd: bool,
        start_window: Option<output::focus::PinnedWindow>,
    ) {
        // Return focus to the window the recording started in, only when
        // output.return_to_start_window is enabled. Keeping `start_window`
        // intact lets the opt-in Hyprland paste guard verify the original
        // window without ever changing focus.
        if self.config.output.return_to_start_window {
            if let Some(ref window) = start_window {
                self.refocus_pinned_window(window).await;
            }
        }

        #[cfg(test)]
        let output_chain = match self.history_test_output_chain.take() {
            Some(chain) => chain,
            None => output::create_output_chain_for_window(output_config, start_window.as_ref()),
        };
        #[cfg(not(test))]
        let output_chain =
            output::create_output_chain_for_window(output_config, start_window.as_ref());

        let history_context = self.history_context();
        let output_options = output::OutputOptions {
            history_context: history_context.as_ref(),
            pre_output_command: output_config.pre_output_command.as_deref(),
            post_output_command: output_config.post_output_command.as_deref(),
            wait_for_modifier_release: output_config.wait_for_modifier_release,
            modifier_release_timeout: std::time::Duration::from_millis(
                output_config.modifier_release_timeout_ms,
            ),
        };

        let (report, delivery) =
            output::output_with_fallback_report(&output_chain, final_text, output_options).await;
        {
            use crate::history::{Outcome, OutputInfo};
            let mode = format!("{:?}", output_config.mode).to_lowercase();
            let auto_submit = output_config.auto_submit;
            let (driver, fell_back, error) = match &delivery {
                Ok(d) => (Some(d.driver.clone()), d.fell_back, None),
                Err(e) => (None, false, Some(e.to_string())),
            };
            let delivered_text = delivery.as_ref().ok().map(|d| d.text.clone());
            self.history_note(|p| {
                if let Some(text) = &delivered_text {
                    p.delivered_text(text);
                }
                p.entry.output = Some(OutputInfo {
                    mode,
                    driver,
                    fell_back,
                });
                p.entry.auto_submit = auto_submit;
                if let Some(err) = error {
                    p.outcome(Outcome::OutputFailed, Some(err));
                }
            });
        }
        match delivery {
            Err(e) => {
                tracing::error!("Output failed: {}", e);
                self.finish_recover_result("error", 0, Some(&e.to_string()));
                if osd {
                    self.publish_osd_outcome(osd::session::OutcomeKind::OutputFailed, 0);
                }
                // Nothing typed or copied: keep the text recoverable,
                // unless [output] keep_undelivered_text is off.
                output::fallback::notify_failed(
                    &report,
                    &e,
                    final_text,
                    self.config.output.keep_undelivered_text,
                )
                .await;
            }
            Ok(delivered) => {
                self.finish_recover_result("ok", final_text.chars().count(), None);
                let copied = copied_outcome(delivered.delivery);
                if osd {
                    match copied {
                        Some((kind, _)) => {
                            self.publish_osd_outcome(kind, final_text.chars().count())
                        }
                        None => self.publish_osd_text_outcome(final_text),
                    }
                }
                self.play_feedback(SoundEvent::TranscriptionComplete);
                let osd_shows_result = osd
                    && osd_shows_copied_outcome(
                        &self.config.osd,
                        self.state_file_path.is_some(),
                        self.osd_session_suppressed
                            .load(std::sync::atomic::Ordering::Relaxed),
                    );
                if let Some((_, why)) = copied.filter(|_| !osd_shows_result) {
                    crate::notification::send_status(
                        "Copied to clipboard",
                        &format!("{} Paste it where you want it.", why),
                        &self.config.output.notification.urgency,
                        crate::notification::Lifetime::Millis(4000),
                    )
                    .await;
                } else if copied.is_none() {
                    // Says "copied to clipboard" (and why, once) when
                    // typing fell back to the clipboard.
                    output::fallback::notify_delivered(
                        &report,
                        final_text,
                        self.config
                            .output
                            .notification
                            .show_edits
                            .then_some(original),
                        &self.config.output.notification,
                        self.config.engine,
                    )
                    .await;
                }
            }
        }
        // After the "Transcribed" notification, which would
        // otherwise replace a post-process or hook failure notice.
        output::deferred_notice::flush().await;
    }

    /// Start transcription task (non-blocking, stores JoinHandle for later completion)
    /// Returns true if transcription was started, false if skipped (too short)
    async fn start_transcription_task(
        &mut self,
        state: &mut State,
        audio_capture: &mut Option<Box<dyn AudioCapture>>,
        model_override: Option<String>,
    ) -> bool {
        self.note_activity();
        let duration = state.recording_duration().unwrap_or_default();
        tracing::info!("Recording stopped ({:.1}s)", duration.as_secs_f32());

        // Tear down the OSD audio-frame emitter for this session (which also
        // closes the incremental Silero VAD tap so the worker can finish draining).
        self.stop_level_emitter();
        let streaming_vad = self.streaming_vad.take();

        // Stop recording before waiting on model loading or doing any
        // transcription work, then restore media immediately.
        let pre_roll_samples = std::mem::take(&mut self.current_take_pre_roll_samples);
        if let Some(mut capture) = audio_capture.take() {
            let max_tail = Duration::from_millis(self.config.audio.stop_tail_ms.into());
            let head = if max_tail.is_zero() {
                Vec::new()
            } else {
                record_until_quiet(capture.as_mut(), max_tail).await
            };
            let stop_result = self
                .finish_capture(capture, true)
                .await
                .map(|rest| [head, rest].concat());
            self.restore_recording_media();

            self.play_feedback(SoundEvent::RecordingStop);

            end_recording_notification(
                "Recording Stopped",
                "Transcribing...",
                &self.config.output.notification,
                self.config.engine,
            )
            .await;

            match stop_result {
                Ok(mut samples) => {
                    let live_samples =
                        audio::pre_roll::live_sample_count(samples.len(), pre_roll_samples);
                    let live_duration = live_samples as f32 / 16000.0;
                    let mut audio_duration = samples.len() as f32 / 16000.0;
                    self.history_note(|p| p.transcribing(live_samples));

                    // Skip if too short (likely accidental press). Warm pre-roll
                    // must NOT count toward the minimum duration guard (#1191).
                    if live_duration < 0.3 {
                        tracing::debug!(
                            "Recording too short ({:.2}s live, {} pre-roll samples), ignoring",
                            live_duration,
                            pre_roll_samples
                        );
                        self.publish_empty_outcome();
                        self.publish_osd_outcome(osd::session::OutcomeKind::TooShort, 0);
                        self.reset_to_idle(state, output::PostOutputOutcome::Empty)
                            .await;
                        return false;
                    }

                    // Voice Activity Detection: skip if no speech detected
                    let mut speech_secs: Option<f32> = None;
                    if let Some(ref vad) = self.vad {
                        let vad_result = if let Some(session) = streaming_vad {
                            session.finish(&samples)
                        } else {
                            vad.detect(&samples)
                        };
                        match vad_result {
                            Ok(result) if !result.has_speech => {
                                self.report_no_speech(&result).await;
                                self.publish_empty_outcome();
                                self.reset_to_idle(state, output::PostOutputOutcome::Empty)
                                    .await;
                                return false;
                            }
                            Ok(result) => {
                                speech_secs = Some(result.speech_duration_secs);
                                tracing::debug!(
                                    "Speech detected: {:.2}s ({:.1}%)",
                                    result.speech_duration_secs,
                                    result.speech_ratio * 100.0
                                );
                                if crate::vad::trim_trailing_silence(&mut samples, &result) {
                                    let trimmed_duration = samples.len() as f32 / 16000.0;
                                    tracing::debug!(
                                        "Trimmed trailing silence: {:.2}s -> {:.2}s (last speech at {:.2}s)",
                                        audio_duration,
                                        trimmed_duration,
                                        result.last_speech_end_secs.unwrap_or(0.0)
                                    );
                                    audio_duration = trimmed_duration;
                                }
                            }
                            Err(e) => {
                                // VAD failed, proceed with transcription anyway
                                tracing::warn!("VAD failed, proceeding anyway: {}", e);
                            }
                        }
                    }

                    tracing::info!("Transcribing {:.1}s of audio...", audio_duration);
                    self.dictation_timing = Some(DictationTiming {
                        audio_secs: audio_duration,
                        speech_secs,
                    });
                    self.transcribing_pre_roll_samples = pre_roll_samples;
                    self.transcribing_model_override = model_override.clone();
                    *state = State::Transcribing {
                        audio: samples.clone(),
                    };
                    self.update_state("transcribing");

                    let transcriber = match self
                        .get_transcriber_for_recording(model_override.as_deref())
                        .await
                    {
                        Ok(transcriber) => transcriber,
                        Err(()) => {
                            self.history_note(|p| {
                                p.outcome(
                                    crate::history::Outcome::TranscriptionFailed,
                                    Some("the model could not be loaded".into()),
                                )
                            });
                            self.reset_to_idle(state, output::PostOutputOutcome::Error)
                                .await;
                            return false;
                        }
                    };

                    // Spawn transcription task (non-blocking)
                    // Hold an Arc clone so the result handler can query
                    // post-transcription metadata (e.g. detected language
                    // for layout hints, issue #180) without re-fetching
                    // the transcriber.
                    self.active_transcriber = Some(transcriber.clone());
                    self.transcription_task = Some(tokio::task::spawn_blocking(move || {
                        transcriber.transcribe(&samples)
                    }));
                    // Do not open `standby_capture` eagerly on hotkey release:
                    // keeping a mic stream open with `level_hub` attached leaves
                    // mic-in-use indicators lit and keeps the GTK4 OSD visible
                    // during transcription and post-processing (#1285). Instead,
                    // `HotkeyEvent::Pressed` opens `standby_capture` on demand if
                    // the user starts a queued push-to-talk take while transcribing.
                    true
                }
                Err(e) => {
                    tracing::warn!("Recording error: {}", e);
                    self.history_note(|p| {
                        p.outcome(
                            crate::history::Outcome::TranscriptionFailed,
                            Some(format!("recording error: {e}")),
                        )
                    });
                    self.publish_osd_outcome(osd::session::OutcomeKind::Error, 0);
                    self.reset_to_idle(state, output::PostOutputOutcome::Error)
                        .await;
                    false
                }
            }
        } else {
            self.restore_recording_media();
            self.reset_to_idle(state, output::PostOutputOutcome::Error)
                .await;
            false
        }
    }

    /// Mark an accepted model upgrade as proven by a successful transcription.
    fn record_model_upgrade_success(&mut self) {
        if !self.model_upgrade_pending {
            return;
        }
        self.model_upgrade_pending = false;
        match crate::model_upgrade::record_first_success(
            &crate::model_upgrade::state_path(),
            self.config.model_name(),
        ) {
            Ok(true) => {
                tracing::info!(
                    "First transcription with the upgraded model succeeded; the previous model can be removed with `voxtype setup migrate --cleanup`"
                );
                // The tray reads offers once at startup; push the cleanup
                // offer now so "Remove old model files" appears without a
                // daemon restart.
                self.refresh_tray_upgrade();
            }
            Ok(false) => {}
            Err(error) => tracing::warn!(%error, "Could not record the model upgrade success"),
        }
    }

    fn refresh_tray_upgrade(&self) {
        #[cfg(target_os = "linux")]
        if let Some(tray) = &self.tray {
            tray.refresh_guidance(self.config.clone(), self.config_path.clone());
        }
    }

    /// Run post-processing for a finalized transcript (normal batch completion
    /// and `streaming_commit = "on_stop"`), honoring `[output] post_process_enabled`,
    /// per-recording `--post-process` / `--no-post-process` overrides, and live
    /// `record cancel` / `record stop --no-post-process` triggers (#924).
    async fn run_post_processing(
        &self,
        recording_post_process: Option<bool>,
        active_profile: Option<&crate::config::Profile>,
        profile_name: Option<&str>,
        processed_text: &str,
        recent_context: Option<&str>,
        vocabulary: Option<&crate::text::vocabulary::Vocabulary>,
    ) -> PostProcessStageOutcome {
        let recording_override =
            recording_post_process.or_else(|| read_bool_override("post_process"));

        if check_cancel_requested() {
            tracing::info!("Post-processing cancelled before start; discarding transcript");
            return PostProcessStageOutcome::Cancelled;
        }

        let skip_requested = check_skip_post_process_requested();
        let enabled = !skip_requested
            && recording_override.unwrap_or(self.config.output.post_process_enabled);
        if !enabled {
            tracing::debug!(
                skip_requested,
                ?recording_override,
                global_enabled = self.config.output.post_process_enabled,
                "Skipping post-processing"
            );
            return PostProcessStageOutcome::Text(processed_text.to_string());
        }

        let profile_processor = active_profile.and_then(|profile| {
            profile.post_process_command.as_ref().map(|cmd| {
                let timeout_ms = profile.post_process_timeout_ms.unwrap_or(30000);
                let profile_config = profile_post_process_config(
                    self.config.output.post_process.as_ref(),
                    cmd,
                    timeout_ms,
                );
                let name = profile_name.unwrap_or_default();
                PostProcessor::new(&profile_config).for_profile(name)
            })
        });

        let (processor, is_profile) = match (&profile_processor, &self.post_processor) {
            (Some(p), _) => (p, true),
            (None, Some(p)) => (p, false),
            (None, None) => return PostProcessStageOutcome::Text(processed_text.to_string()),
        };

        if is_profile {
            tracing::info!(
                "Post-processing with profile: {:?}, has_context: {}",
                profile_name.unwrap_or_default(),
                recent_context.is_some()
            );
            tracing::debug!("Post-processing context: {:?}", recent_context);
        } else {
            tracing::info!("Post-processing, has_context: {}", recent_context.is_some());
            tracing::debug!(
                "Post-processing input: {:?}, context: {:?}",
                processed_text,
                recent_context
            );
        }

        match processor
            .process_cancellable(
                processed_text,
                recent_context,
                vocabulary,
                wait_for_post_process_control(),
            )
            .await
        {
            crate::output::post_process::PostProcessResult::Completed(result) => {
                tracing::info!("Post-processed: changed: {}", result != processed_text);
                tracing::debug!("Post-processed result: {:?}", result);
                PostProcessStageOutcome::Text(result)
            }
            crate::output::post_process::PostProcessResult::Skipped => {
                tracing::info!("Post-processing skipped; delivering raw transcript");
                PostProcessStageOutcome::Text(processed_text.to_string())
            }
            crate::output::post_process::PostProcessResult::Cancelled => {
                tracing::info!("Post-processing cancelled; discarding transcript");
                PostProcessStageOutcome::Cancelled
            }
        }
    }

    /// Cleanly abort an in-flight post-processing stage on `record cancel`:
    /// discard the transcript, resolve any `--wait` caller immediately, and
    /// reset the daemon to Idle (#924).
    async fn cancel_post_processing(&mut self, state: &mut State) {
        if let Some(path) = self
            .streaming_recovery_file_output_path
            .as_deref()
            .map(PathBuf::from)
            .or_else(|| peek_file_output_path(&self.config))
        {
            write_result_sidecar(&path, &TranscriptOutcome::empty());
        }
        self.publish_osd_outcome(osd::session::OutcomeKind::Cancelled, 0);
        self.play_feedback(SoundEvent::Cancelled);
        self.reset_to_idle(state, output::PostOutputOutcome::Cancelled)
            .await;
        end_recording_notification(
            "Cancelled",
            "Post-processing aborted",
            &self.config.output.notification,
            self.config.engine,
        )
        .await;
    }

    /// Handle transcription completion (called when transcription_task completes)
    async fn handle_transcription_result(
        &mut self,
        state: &mut State,
        result: std::result::Result<TranscriptionResult, tokio::task::JoinError>,
    ) {
        let failed = match &result {
            Ok(Err(_)) => true,
            Err(error) => !error.is_cancelled(),
            _ => false,
        };
        self.handle_transcription_result_inner(state, result).await;
        // A streaming session that typed nothing, or failed and was
        // recovered, delivers its text through the batch result path.
        self.log_stop_to_delivery("batch output");
        // The dictation is over whichever way it ended.
        self.recording_profile = None;
        self.transcribing_pre_roll_samples = 0;
        self.transcribing_model_override = None;
        self.pending_output_overrides = None;
        // Backstop: ensure a recovered take never leaves `--wait` hanging.
        self.finish_recover_result(
            if failed { "error" } else { "empty" },
            0,
            if failed {
                Some("recovered transcription failed")
            } else {
                None
            },
        );
        if failed {
            self.show_tray_error();
        }
        // The inner handler owns the last reference to an on-demand
        // transcriber, so by here the model has been dropped.
        if self.config.on_demand_loading() {
            release_freed_memory();
        }
        self.note_activity();
    }

    async fn handle_transcription_result_inner(
        &mut self,
        state: &mut State,
        result: std::result::Result<TranscriptionResult, tokio::task::JoinError>,
    ) {
        // Take ownership of the transcriber Arc we cloned at spawn time so it
        // is dropped on every exit path (success, transcription error, or
        // task error). The Ok(Ok(_)) branch consults it for the language
        // layout hint before letting it drop.
        let active_transcriber = self.active_transcriber.take();
        // Consumed regardless of outcome so it never leaks into the next
        // recording if we bail out early (#777).
        let timing = self.dictation_timing.take();
        if let Some(engine) = active_transcriber.as_ref() {
            self.history_transcriber_metadata(engine.as_ref());
        }
        self.history_note(|pending| pending.transcribed());
        match result {
            Ok(Ok(text)) => {
                if text.is_empty() {
                    tracing::debug!("Transcription was empty");
                    self.finish_recover_result("empty", 0, Some("transcription was empty"));
                    self.publish_osd_outcome(osd::session::OutcomeKind::Empty, 0);
                    // An empty transcription is still a completed recording
                    // session: return focus to the start window so the user
                    // ends up where they began, not wherever they wandered
                    // while speaking. Cancel paths skip this deliberately.
                    self.restore_start_window().await;
                    self.reset_to_idle(state, output::PostOutputOutcome::Empty)
                        .await;
                } else {
                    // The length and the engine at info, the words only at
                    // debug. The service logs to the journal at info, and the
                    // journal keeps what it is given: logging the text there
                    // would retain every dictation whatever the user chose
                    // for history, failed recordings and undelivered text.
                    tracing::info!(
                        "Transcribed {} chars ({} engine)",
                        text.chars().count(),
                        self.recording_engine
                    );
                    tracing::debug!("Transcribed: {:?}", text);
                    crate::text::learn::record_last_transcript(&text);
                    self.record_model_upgrade_success();

                    // Take any in-memory overrides restored by `record recover`
                    // up front so reading them does not conflict with borrows
                    // on `self.vocabularies` below (#1193).
                    let mut pending_overrides = self.pending_output_overrides.take();

                    // Resolve the profile before cleanup because vocabulary is
                    // the first profile-aware stage in the cleanup pipeline.
                    let profile_override = self.recording_profile();
                    let recording_post_process = self.recording_post_process.take();
                    let active_profile = profile_override
                        .as_ref()
                        .and_then(|name| self.config.get_profile(name))
                        .cloned();

                    if let Some(profile_name) = &profile_override {
                        if active_profile.is_none() {
                            tracing::warn!(
                                "Profile '{}' not found in config, using default settings",
                                profile_name
                            );
                        }
                    }

                    // Apply text processing (replacements, punctuation)
                    let vocabulary = self.vocabularies.for_profile(profile_override.as_deref());
                    let processed_text = self.text_processor.process_recording(
                        &text,
                        vocabulary,
                        self.session_text_is_english,
                    );
                    if processed_text != text {
                        tracing::debug!("After text processing: {:?}", processed_text);
                    }

                    // Smart auto-submit: detect "submit" trigger word at end
                    // CLI override (--smart-auto-submit / --no-smart-auto-submit) takes priority
                    let smart_auto_submit_cli = pending_overrides
                        .as_mut()
                        .and_then(|o| o.smart_auto_submit.take())
                        .or_else(|| read_bool_override("smart_auto_submit"));
                    let (processed_text, smart_submit) = self
                        .text_processor
                        .detect_submit(&processed_text, smart_auto_submit_cli);
                    if smart_submit {
                        tracing::debug!(
                            "Smart auto-submit triggered, stripped text: {:?}",
                            processed_text
                        );
                    }

                    // Text processing left nothing (a take of only "um" or
                    // "uh"): the take ends like an empty one instead of
                    // running the command on nothing. A bare "submit" still
                    // presses Enter. Only spaces count as nothing: a take of
                    // a spoken "new line" or "tab" (or a replacement to one)
                    // is a line break or tab the user asked for.
                    if processed_text.trim_matches(' ').is_empty() && !smart_submit {
                        tracing::debug!(
                            "Nothing left after text processing, skipping post-processing"
                        );
                        // A `record stop --wait` client hears "empty" at once,
                        // as it did when the empty text was written.
                        self.finish_recover_result("empty", 0, Some("transcription was empty"));
                        self.publish_empty_outcome();
                        self.publish_osd_outcome(osd::session::OutcomeKind::Empty, 0);
                        self.reset_to_idle(state, output::PostOutputOutcome::Empty)
                            .await;
                        return;
                    }

                    // Get context from last dictation if within 60 seconds
                    let recent_context = self.last_dictation.as_ref().and_then(|(text, when)| {
                        if when.elapsed() < Duration::from_secs(60) {
                            Some(text.clone())
                        } else {
                            None
                        }
                    });
                    // Apply post-processing command (profile overrides default)
                    let final_text = match self
                        .run_post_processing(
                            recording_post_process,
                            active_profile.as_ref(),
                            profile_override.as_deref(),
                            &processed_text,
                            recent_context.as_deref(),
                            vocabulary,
                        )
                        .await
                    {
                        PostProcessStageOutcome::Text(text) => text,
                        PostProcessStageOutcome::Cancelled => {
                            self.cancel_post_processing(state).await;
                            return;
                        }
                    };

                    // Track last dictation for context in subsequent post-processing
                    self.last_dictation = Some((final_text.clone(), Instant::now()));

                    // Dictation stats: word count of the final (post-processed)
                    // text over speech time when VAD ran, else total audio time (#777).
                    if let Some(timing) = timing {
                        let words = count_words(&final_text);
                        let wpm = if let Some(s) = timing.speech_secs.filter(|s| *s > 0.1) {
                            Some(words as f32 / s * 60.0)
                        } else {
                            (timing.audio_secs > 0.1)
                                .then_some(words as f32 / timing.audio_secs * 60.0)
                        };
                        let speech_str = match timing.speech_secs {
                            Some(s) => format!("{:.2}s", s),
                            None => "none".to_string(),
                        };
                        let wpm_str = wpm
                            .map(|w| format!("{:.0}", w))
                            .unwrap_or_else(|| "none".to_string());
                        tracing::info!(
                            "DictationStats: words={} audio={:.2}s speech={} wpm={}",
                            words,
                            timing.audio_secs,
                            speech_str,
                            wpm_str
                        );
                    }

                    if smart_submit {
                        tracing::debug!(
                            "Smart auto-submit: final text after post-processing: {:?}",
                            final_text
                        );
                    }

                    // Check for output mode override from CLI flags (or
                    // restored in-memory overrides from `record recover`).
                    let output_override = pending_overrides
                        .as_mut()
                        .and_then(|o| o.output_mode_raw.take())
                        .and_then(|raw| parse_output_mode_override_value(raw.trim()))
                        .or_else(read_output_mode_override);

                    // Check if profile specifies output mode override
                    let profile_output_mode = active_profile.and_then(|p| p.output_mode.clone());

                    // A streaming recovery keeps the resolved file target from
                    // session start, after consuming its one-shot override.
                    let file_output_path =
                        self.streaming_recovery_file_output_path.take().or_else(|| {
                            self.resolve_file_output_path(
                                &output_override,
                                profile_output_mode.clone(),
                            )
                        });

                    // Consume the per-recording boolean overrides before any
                    // early return below. File output returns without building
                    // an output chain, and these sentinels used to survive it:
                    // the next recording (typically the user's own hotkey, in
                    // type mode) then picked them up. Any client that passes
                    // --no-auto-submit with --file hit this on every dictation.
                    let auto_submit_override = pending_overrides
                        .as_mut()
                        .and_then(|o| o.auto_submit.take())
                        .or_else(|| read_bool_override("auto_submit"));
                    let shift_enter_override = pending_overrides
                        .as_mut()
                        .and_then(|o| o.shift_enter.take())
                        .or_else(|| read_bool_override("shift_enter"));

                    {
                        let language = active_transcriber
                            .as_ref()
                            .and_then(|t| t.last_detected_language());
                        let profile = profile_override.clone();
                        self.history_note(|p| {
                            p.texts(&text, &final_text);
                            if language.is_some() {
                                p.entry.language = language;
                            }
                            p.entry.profile = profile;
                        });
                    }

                    if let Some(output_path) = file_output_path {
                        *state = State::Outputting {
                            text: final_text.clone(),
                        };

                        let delivery = self.deliver_file_output(&output_path, &final_text).await;
                        {
                            use crate::history::{Outcome, OutputInfo};
                            let (fell_back, error) = match &delivery {
                                FileDelivery::Written => (false, None),
                                FileDelivery::FellBack(_) => (true, None),
                                FileDelivery::Lost(err) => (false, Some(err.to_string())),
                            };
                            let fallback_text =
                                fell_back.then(|| output::delivered_form(&final_text).into_owned());
                            self.history_note(|p| {
                                // The file gets the text as is; the clipboard
                                // fallback gets it through the output chain.
                                if let Some(text) = &fallback_text {
                                    p.delivered_text(text);
                                }
                                p.entry.output = Some(OutputInfo {
                                    mode: "file".into(),
                                    driver: Some(
                                        if fell_back { "clipboard" } else { "file" }.into(),
                                    ),
                                    fell_back,
                                });
                                if let Some(err) = error {
                                    p.outcome(Outcome::OutputFailed, Some(err));
                                }
                            });
                        }
                        match delivery {
                            FileDelivery::Written => {
                                let mode_str = match self.config.output.file_mode {
                                    FileMode::Overwrite => "wrote",
                                    FileMode::Append => "appended",
                                };
                                tracing::info!("{} transcription to {:?}", mode_str, output_path);
                                let chars = final_text.chars().count();
                                let outcome = if final_text.is_empty() {
                                    self.finish_recover_result("empty", 0, None);
                                    TranscriptOutcome::empty()
                                } else {
                                    self.finish_recover_result("ok", chars, None);
                                    TranscriptOutcome::ok(chars)
                                };
                                write_result_sidecar(&output_path, &outcome);
                                self.publish_osd_text_outcome(&final_text);
                                self.play_feedback(SoundEvent::TranscriptionComplete);
                            }
                            FileDelivery::FellBack(err) => {
                                let msg = format!("{err}; copied to the clipboard instead");
                                self.finish_recover_result(
                                    "ok",
                                    final_text.chars().count(),
                                    Some(&msg),
                                );
                                write_result_sidecar(&output_path, &TranscriptOutcome::error(&msg));
                                self.publish_osd_text_outcome(&final_text);
                                self.play_feedback(SoundEvent::TranscriptionComplete);
                            }
                            FileDelivery::Lost(err) => {
                                self.finish_recover_result("error", 0, Some(&err));
                                write_result_sidecar(&output_path, &TranscriptOutcome::error(&err));
                                self.publish_osd_outcome(
                                    osd::session::OutcomeKind::OutputFailed,
                                    0,
                                );
                                self.play_feedback(SoundEvent::Error);
                            }
                        }
                        output::deferred_notice::flush().await;

                        *state = State::Idle;
                        self.update_state("idle");
                        return;
                    }

                    // Create output chain with potential mode override (for non-file modes)
                    // Priority: 1. CLI override, 2. profile output_mode, 3. config default
                    let mut output_config = match output_override {
                        Some(OutputOverride::Mode(mode)) => {
                            let mut config = self.config.output.clone();
                            config.mode = mode;
                            config
                        }
                        _ => {
                            if let Some(mode) = profile_output_mode {
                                let mut config = self.config.output.clone();
                                config.mode = mode;
                                config
                            } else {
                                self.config.output.clone()
                            }
                        }
                    };

                    // Per-app auto-submit rules ([output.auto_submit_apps])
                    // sit between the config default and the per-recording
                    // overrides below, so --auto-submit/--no-auto-submit and
                    // the smart "submit" keyword still win for one dictation.
                    if let Some(submit) = window::auto_submit_override(&output_config).await {
                        output_config.auto_submit = submit;
                    }

                    // Apply per-recording boolean overrides
                    if let Some(auto_submit) = auto_submit_override {
                        output_config.auto_submit = auto_submit;
                    }
                    if let Some(shift_enter) = shift_enter_override {
                        output_config.shift_enter_newlines = shift_enter;
                    }

                    // If smart auto-submit triggered, enable auto_submit for this cycle
                    if smart_submit {
                        output_config.auto_submit = true;
                    }

                    // Inject keyboard layout/variant hints derived from the
                    // transcriber's detected language (issue #180). Skipped
                    // per field when the user has already set explicit
                    // `eitype_xkb_*` / `dotool_xkb_*` values, so static
                    // configuration wins over auto-detection.
                    if let Some(ref transcriber) = active_transcriber {
                        if let Some(lang) = transcriber.last_detected_language() {
                            let applied = output_config.apply_language_xkb_hint(&lang);
                            if applied.is_empty() {
                                tracing::debug!(
                                    "No XKB mapping for detected language '{}'; \
                                     not setting a layout or variant hint",
                                    lang
                                );
                            } else {
                                if applied.eitype_layout_applied {
                                    if let Some(ref layout) = applied.layout {
                                        tracing::debug!(
                                            "Auto layout for eitype: language='{}' -> layout='{}'",
                                            lang,
                                            layout
                                        );
                                    }
                                }
                                if applied.dotool_layout_applied {
                                    if let Some(ref layout) = applied.layout {
                                        tracing::debug!(
                                            "Auto layout for dotool: language='{}' -> layout='{}'",
                                            lang,
                                            layout
                                        );
                                    }
                                }
                                if applied.eitype_variant_applied {
                                    if let Some(ref variant) = applied.variant {
                                        tracing::debug!(
                                            "Auto variant for eitype: language='{}' -> variant='{}'",
                                            lang,
                                            variant
                                        );
                                    }
                                }
                                if applied.dotool_variant_applied {
                                    if let Some(ref variant) = applied.variant {
                                        tracing::debug!(
                                            "Auto variant for dotool: language='{}' -> variant='{}'",
                                            lang,
                                            variant
                                        );
                                    }
                                }
                            }
                        }
                    }

                    if self.pipelines_dictation() && self.hotkey_down {
                        tracing::info!(
                            "Hotkey held for the next dictation; output waits for the release"
                        );
                        let history = self.history_take();
                        let start_window = self.pinned_start_window.take();
                        self.finish_recover_result("ok", final_text.chars().count(), None);
                        self.deferred_output = Some(DeferredOutput {
                            config: output_config,
                            text: final_text,
                            original: text.clone(),
                            history,
                            start_window,
                        });
                        *state = State::Idle;
                        self.update_state("idle");
                        return;
                    }

                    *state = State::Outputting {
                        text: final_text.clone(),
                    };
                    let start_window = self.pinned_start_window.take();
                    self.deliver_dictation(&output_config, &final_text, &text, true, start_window)
                        .await;

                    *state = State::Idle;
                    self.update_state("idle");
                }
            }
            Ok(Err(e)) => {
                tracing::error!("Transcription failed: {}", e);
                self.finish_recover_result("error", 0, Some(&e.to_string()));
                self.history_note(|p| {
                    p.outcome(
                        crate::history::Outcome::TranscriptionFailed,
                        Some(e.to_string()),
                    )
                });
                self.notify_gpu_unavailable(&e, "").await;
                self.publish_osd_outcome(osd::session::OutcomeKind::Error, 0);
                self.keep_failed_recording(state).await;
                self.restore_start_window().await;
                self.reset_to_idle(state, output::PostOutputOutcome::Error)
                    .await;
            }
            Err(e) => {
                // JoinError - task was cancelled or panicked
                let outcome = if !join_error_poisons_engine(&e) {
                    tracing::debug!("Transcription task was cancelled");
                    self.finish_recover_result("empty", 0, Some("recovery cancelled"));
                    self.history_note(|p| p.outcome(crate::history::Outcome::Cancelled, None));
                    output::PostOutputOutcome::Cancelled
                } else {
                    tracing::error!("Transcription task panicked: {}", e);
                    self.finish_recover_result(
                        "error",
                        0,
                        Some("the transcription engine crashed"),
                    );
                    self.history_note(|p| {
                        p.outcome(
                            crate::history::Outcome::TranscriptionFailed,
                            Some("the transcription engine crashed".into()),
                        )
                    });
                    self.publish_osd_outcome(osd::session::OutcomeKind::Error, 0);
                    self.keep_failed_recording(state).await;

                    // spawn_blocking already kept the panic from reaching the
                    // daemon, so this is not about survival. It is about not
                    // reusing an engine whose internal state is whatever the
                    // panic left behind: drop the cached model so the next
                    // recording loads a clean one (#643).
                    //
                    // Only on a real panic. A cancellation is our own doing
                    // and leaves the engine perfectly usable.
                    if let Some(ref mut mm) = self.model_manager {
                        let dropped = mm.drop_loaded_models();
                        if dropped > 0 {
                            tracing::warn!(
                                "Dropped {} cached model(s) after the panic; \
                                 the next recording will reload",
                                dropped
                            );
                        }
                    }
                    // model_manager only covers Whisper. Every other engine
                    // clones from transcriber_preloaded, so a poisoned
                    // instance there has to be discarded the same way;
                    // get_transcriber_for_recording re-creates it on the
                    // next recording.
                    if self.transcriber_preloaded.take().is_some() {
                        tracing::debug!("Discarded poisoned preloaded transcriber");
                        tracing::warn!(
                            "Dropped the preloaded transcriber after the panic; \
                             the next recording will re-create it"
                        );
                    }
                    // A panicked transcription task still ends the recording
                    // session: hand focus back to the start window. The cancel
                    // branch above deliberately skips this.
                    self.restore_start_window().await;
                    output::PostOutputOutcome::Error
                };
                self.reset_to_idle(state, outcome).await;
            }
        }
    }

    fn note_idle_transition(&self, state_name: &str) {
        use std::sync::atomic::Ordering;
        let idle = state_name == "idle";
        let was_idle = self.last_state_idle.swap(idle, Ordering::Relaxed);
        if idle && !was_idle {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0);
            self.idle_since.store(now, Ordering::Relaxed);
        }
    }

    /// Whether a start request stamped `issued_at` was issued while the
    /// daemon was still busy with the previous dictation. Requests with no
    /// stamp (a bare SIGUSR1) are taken as current. So is every request
    /// while `idle_since` is ahead of the wall clock: the clock stepped back
    /// after the daemon went idle (an NTP correction, say), and stamps taken
    /// since then cannot be ordered against it (#1200).
    fn start_request_predates_idle(&self, issued_at: Option<u128>) -> bool {
        let idle_since = u128::from(self.idle_since.load(std::sync::atomic::Ordering::Relaxed));
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        if idle_since > now {
            tracing::debug!(
                "The clock went back since the daemon went idle; taking the start request as current"
            );
            return false;
        }
        matches!(issued_at, Some(issued) if idle_since > 0 && issued < idle_since)
    }

    /// Forget the Whisper bridge decision, for a new setup.
    pub(crate) fn reset_whisper_bridge(&self) {
        self.whisper_bridge
            .store(0, std::sync::atomic::Ordering::Relaxed);
    }

    /// The engine whose loading path the daemon takes. Normally the
    /// configured engine; while in-process Whisper is bridged to Voxtype
    /// Cloud (its model still downloading, `[voxtype-cloud] bridge = true`),
    /// the factory path instead, so the bridge transcriber is the one used
    /// and stays in charge after it switches to the local model.
    fn dispatch_engine(&self) -> crate::config::TranscriptionEngine {
        use std::sync::atomic::Ordering;
        let engine = self.config.engine;
        if engine != crate::config::TranscriptionEngine::Whisper {
            return engine;
        }
        let mut decided = self.whisper_bridge.load(Ordering::Relaxed);
        if decided == 0 {
            decided = if crate::transcribe::bridge::should_bridge(&self.config) {
                1
            } else {
                2
            };
            self.whisper_bridge.store(decided, Ordering::Relaxed);
        }
        if decided == 1 {
            crate::config::TranscriptionEngine::VoxtypeCloud
        } else {
            engine
        }
    }

    /// Record a GPU crash the previous daemon left a breadcrumb for, tell the
    /// user when the GPU is off because of one, and start leaving
    /// breadcrumbs for this run.
    async fn check_gpu_quarantine(&mut self) {
        let crashed = crate::gpu_quarantine::check_previous_run();
        crate::gpu_quarantine::enable_breadcrumbs();
        let crate::gpu_quarantine::Verdict::Cpu(quarantine) = crate::gpu_quarantine::verdict()
        else {
            return;
        };
        self.gpu_quarantined_at_start = true;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let summary = quarantine.summary(now);
        tracing::warn!("{}", summary);
        // Once per crash, not on every restart while the GPU stays off.
        if crashed.is_some() {
            send_notification_with_lifetime(
                "Voxtype restarted after a GPU crash",
                &summary,
                false,
                self.config.engine,
                "normal",
                Lifetime::Millis(15000),
            )
            .await;
        }
    }

    /// Load the transcription model at startup (on_demand_loading off).
    fn preload_transcriber(
        &mut self,
        model_manager: &mut ModelManager,
    ) -> std::result::Result<(), crate::error::TranscribeError> {
        match self.dispatch_engine() {
            crate::config::TranscriptionEngine::Whisper => {
                if self.config.sentence_streaming().is_some() {
                    // The manager serves whole recordings from the instance
                    // that live dictation streams from.
                    let transcriber: Arc<dyn Transcriber> =
                        Arc::from(crate::transcribe::create_transcriber(&self.config)?);
                    model_manager.adopt_primary(transcriber.clone());
                    self.transcriber_preloaded = Some(transcriber);
                } else if self.config.whisper.streaming {
                    // Streaming needs the transcriber in `transcriber_preloaded`
                    // so try_start_streaming can find it. The factory returns
                    // the sliding-window wrapper when `Config::streaming_enabled()`.
                    self.transcriber_preloaded = Some(Arc::from(
                        crate::transcribe::create_transcriber(&self.config)?,
                    ));
                } else {
                    // Use model manager for Whisper
                    model_manager.preload_primary()?;
                }
            }
            crate::config::TranscriptionEngine::Parakeet
            | crate::config::TranscriptionEngine::Moonshine
            | crate::config::TranscriptionEngine::SenseVoice
            | crate::config::TranscriptionEngine::Paraformer
            | crate::config::TranscriptionEngine::Dolphin
            | crate::config::TranscriptionEngine::Omnilingual
            | crate::config::TranscriptionEngine::Cohere
            | crate::config::TranscriptionEngine::Gguf
            | crate::config::TranscriptionEngine::TinyAsr
            | crate::config::TranscriptionEngine::OpenVino
            | crate::config::TranscriptionEngine::Soniox
            | crate::config::TranscriptionEngine::Deepgram
            | crate::config::TranscriptionEngine::Xai
            | crate::config::TranscriptionEngine::AssemblyAi
            | crate::config::TranscriptionEngine::ElevenLabs
            | crate::config::TranscriptionEngine::VoxtypeCloud => {
                // Non-Whisper engines do their own setup; the cloud engines just
                // validate API key + endpoint at construction (no model to download).
                self.transcriber_preloaded = Some(Arc::from(
                    crate::transcribe::create_transcriber(&self.config)?,
                ));
            }
        }
        Ok(())
    }

    /// Put a loaded transcriber where the active engine looks for it.
    fn install_transcriber(&mut self, transcriber: Arc<dyn Transcriber>) {
        let sentences = self.config.sentence_streaming().is_some();
        let managed = self.config.engine == crate::config::TranscriptionEngine::Whisper
            && (sentences || !self.config.whisper.streaming);
        match self.model_manager.as_mut().filter(|_| managed) {
            Some(manager) if sentences => {
                manager.adopt_primary(transcriber.clone());
                self.transcriber_preloaded = Some(transcriber);
            }
            Some(manager) => manager.adopt_primary(transcriber),
            None => self.transcriber_preloaded = Some(transcriber),
        }
    }

    /// Load the model at startup, and keep running when that fails.
    ///
    /// A daemon that exited here took the tray, status, OSD, meetings and
    /// history down with it, and systemd restarted it into the same failure
    /// every few seconds. Running on leaves all of that working, and the
    /// first recording loads the model again the way on-demand loading
    /// does, so a model downloaded since recovers without a restart. That
    /// recording reports its own failure through the per-recording notice.
    /// Sets `model_failed_at_startup` when the model did not load.
    async fn preload_at_startup(
        &mut self,
        model_manager: &mut ModelManager,
        variant_mismatch_notified: bool,
    ) {
        let Err(e) = self.preload_transcriber(model_manager) else {
            self.note_activity();
            tracing::info!("Model loaded, ready for voice input");
            return;
        };
        self.model_failed_at_startup = true;
        let _ = std::fs::write(
            Config::runtime_dir().join(crate::status_json::MODEL_UNAVAILABLE_FILE),
            format!("{e}\n"),
        );
        tracing::error!("Failed to preload model: {}", e);
        tracing::warn!(
            "Voxtype keeps running without a loaded model; the next recording tries to load it again"
        );
        // A variant mismatch was already explained; this failure is its
        // consequence, and a second notice would replace the fix. With
        // nothing set up at all, the first-run choice is the one notice.
        if !variant_mismatch_notified && !self.first_run.needed_at_startup {
            self.notify_startup_model_failure(&e).await;
        }
    }

    /// The model failed to load at startup. Each restart (a config edit, a
    /// login, `systemctl --user restart voxtype`) fails the same way, so
    /// the notice is posted once per distinct failure: a marker in the
    /// runtime directory remembers the last one until a model loads.
    async fn notify_startup_model_failure(&self, err: &crate::error::TranscribeError) {
        let model = self.config.model_name();
        let key = format!("{}|{}|{}", self.config.engine.name(), model, err);
        let marker = Config::runtime_dir().join(STARTUP_FAILURE_MARKER);
        if std::fs::read_to_string(&marker).ok().as_deref() == Some(key.as_str()) {
            tracing::debug!("Startup failure already notified; not repeating it");
            return;
        }
        let _ = std::fs::write(&marker, &key);
        let notice = crate::failure_notice::model_load_failed(&self.config, model, err, true);
        self.post_failure_notice(&notice).await;
    }

    /// Inspect 1.x multi-binary/shim/systemd artifacts once per startup.
    /// Logs actionable warnings and sends a single deduplicated desktop
    /// notification (via `$XDG_STATE_HOME/voxtype/legacy-binary-notified`) when
    /// an active systemd unit or `voxtype` shim points to a stale 1.x target.
    fn warn_on_legacy_1x_artifacts(&self) {
        let paths = crate::setup::legacy_cleanup::SystemPaths::live();
        let report = crate::setup::legacy_cleanup::inspect(&paths);
        if report.is_empty() {
            let _ = crate::setup::legacy_cleanup::startup_notification_if_needed(&paths, &report);
            return;
        }
        for item in &report.artifacts {
            tracing::warn!(
                path = %item.path.display(),
                fix = %item.remediation_command,
                "Legacy 1.x artifact detected: {}",
                item.detail
            );
        }
        if let Some((title, body)) =
            crate::setup::legacy_cleanup::startup_notification_if_needed(&paths, &report)
        {
            crate::notification::send_sync(&title, &body);
        }
    }

    /// Inspect configured engine, `[dictation] local_engine`, `[profiles.*]`,
    /// and `models_dir` for retired 1.x ONNX models or deprecated Whisper
    /// quantizations before preloading. Returns `true` if the active local
    /// engine itself was removed in 2.0 and a notification was emitted.
    fn warn_on_legacy_1x_models(&self) -> bool {
        let status = crate::model_upgrade::status_for_config(&self.config);
        let marker = Config::state_dir().join("legacy-model-notified");
        let active_removed = status.removal_notice.is_some();

        if let Some(notice) = &status.removal_notice {
            tracing::warn!("{}", notice.message);
        }
        for prof in &status.profile_offers {
            tracing::warn!(
                profile = %prof.profile,
                engine = %prof.current.engine,
                model = %prof.current.model,
                "Profile uses 1.x model removed in 2.0; run `voxtype setup migrate --profile {}`",
                prof.profile
            );
        }
        if !status.models_dir_artifacts.is_empty() {
            tracing::info!(
                count = status.models_dir_artifacts.len(),
                "Found unused 1.x model artifacts in models_dir (kept until `voxtype setup migrate --cleanup`)"
            );
        }

        let Some(notice) = status.removal_notice.as_ref() else {
            if status.profile_offers.is_empty() {
                let _ = std::fs::remove_file(&marker);
                return false;
            }
            let fp = status
                .profile_offers
                .iter()
                .map(|p| format!("{}:{}:{}", p.profile, p.current.engine, p.current.model))
                .collect::<Vec<_>>()
                .join(",");
            if std::fs::read_to_string(&marker)
                .ok()
                .as_deref()
                .map(str::trim)
                != Some(fp.as_str())
            {
                if let Some(dir) = marker.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(&marker, format!("{fp}\n"));
                let names = status
                    .profile_offers
                    .iter()
                    .map(|p| p.profile.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                crate::notification::send_sync(
                    "Voxtype: 1.x profile model needs migration",
                    &format!(
                        "Profile(s) [{names}] use 1.x models removed in voxtype 2.0. \
                         Run `voxtype setup migrate` to update."
                    ),
                );
            }
            return false;
        };

        let fp = format!("{}|{}", status.current.engine, status.current.model);
        if std::fs::read_to_string(&marker)
            .ok()
            .as_deref()
            .map(str::trim)
            != Some(fp.as_str())
        {
            if let Some(dir) = marker.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(&marker, format!("{fp}\n"));
            let offer_hint = status
                .offers
                .first()
                .map(|o| format!(" Run `voxtype setup migrate --accept {}`.", o.id))
                .unwrap_or_else(|| " Run `voxtype setup migrate`.".to_string());
            crate::notification::send_sync(
                "Voxtype: 1.x model removed in 2.0",
                &format!("{}{offer_hint}", notice.message),
            );
        }
        active_removed
    }

    /// Fire a desktop notification when the daemon has no WAYLAND_DISPLAY or
    /// DISPLAY, which is how a systemd service started before the compositor
    /// imported its environment looks: every typing and clipboard tool fails
    /// and dictation goes nowhere. Not needed when output goes to a file.
    #[cfg(target_os = "linux")]
    fn warn_on_missing_display_env(&self) {
        let out = &self.config.output;
        if out.mode == crate::config::OutputMode::File && out.file_path.is_some() {
            return;
        }
        if !output::session::display_env_missing() {
            return;
        }
        let under_systemd = std::env::var_os("INVOCATION_ID").is_some();
        let (title, body) = output::session::display_env_notice(under_systemd);
        tracing::warn!("{}: {}", title, body.replace('\n', " "));
        crate::notification::send_sync(&title, &body);
    }

    /// Run the daemon main loop
    /// Start the local API when `[api] enabled`. Returns the receiver the
    /// main loop answers lease requests on, and the server handle, which
    /// stops the server when dropped. A bind failure is reported and the
    /// daemon carries on without the API.
    async fn start_api(
        &self,
    ) -> (
        Option<tokio::sync::mpsc::Receiver<crate::stt_api::DaemonRequest>>,
        Option<crate::stt_api::ServerHandle>,
    ) {
        let api = &self.config.api;
        if !api.enabled {
            return (None, None);
        }
        // Resolved before binding: a key the user configured but that
        // cannot be read must keep the API closed, not open it without a key.
        let api_key = match crate::stt_api::key::resolve(api.api_key_file.as_deref()) {
            Ok(key) => key,
            Err(e) => {
                tracing::error!("Local API not started: {}", e);
                notification::send_status(
                    "Voxtype: local API not started",
                    &e.to_string(),
                    "normal",
                    Lifetime::Millis(15000),
                )
                .await;
                return (None, None);
            }
        };
        let (listener, adopted) = match crate::stt_api::adopt_or_bind(api) {
            Ok(bound) => bound,
            Err(e) => {
                tracing::error!(
                    "Local API could not listen on {}: {}. Dictation is unaffected; change \
                     [api] port or host and restart the daemon.",
                    api.base_url(),
                    e
                );
                notification::send_status(
                    "Voxtype: local API not started",
                    &format!("Could not listen on {}: {}", api.base_url(), e),
                    "normal",
                    Lifetime::Millis(15000),
                )
                .await;
                return (None, None);
            }
        };
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        let backend = Arc::new(crate::stt_api::DaemonBackend::new(
            crate::stt_api::ModelInfo::from_config(&self.config),
            tx,
        ));
        let mut options = crate::stt_api::ServeOptions::from_config(api);
        // A socket from systemd listens where its unit says, not where
        // [api] host does.
        if let Ok(addr) = listener.local_addr() {
            options.loopback_only = addr.ip().is_loopback();
        }
        match &api_key {
            Some(key) => tracing::info!("Local API requires a bearer key (from {})", key.source),
            None => tracing::info!("Local API requires no key"),
        }
        let keyed = api_key.is_some();
        options.api_key = api_key;
        match crate::stt_api::serve(listener, options, backend) {
            Ok(server) => {
                let addr = server.local_addr();
                if adopted {
                    tracing::info!("Local API listening on {} (socket from systemd)", addr);
                } else {
                    tracing::info!("Local API listening on {}/v1", api.base_url());
                }
                if !addr.ip().is_loopback() && !keyed {
                    tracing::warn!(
                        "Local API is reachable from the network at {} with NO KEY: anyone \
                         who can reach it can use your model. Set a key (VOXTYPE_LOCAL_API_KEY \
                         or ~/.config/voxtype/keys/local-api), or [api] host = \"127.0.0.1\".",
                        addr
                    );
                } else if !addr.ip().is_loopback() {
                    tracing::warn!(
                        "Local API is reachable from the network at {} over plain HTTP; the \
                         bearer key is sent unencrypted.",
                        addr
                    );
                }
                (Some(rx), Some(server))
            }
            Err(e) => {
                tracing::error!("Local API could not start: {}", e);
                (None, None)
            }
        }
    }

    /// Answer the local API's request for the engine. Refuses while the
    /// user is dictating or in a meeting: the API never starts work on the
    /// model then. Never loads a model on this loop; when none is resident
    /// the API builds its own for the request.
    fn api_lease(&mut self, state: &State) -> crate::stt_api::Lease {
        use crate::stt_api::{BusyReason, Lease};
        let meeting = self.meeting_soundcheck.is_some()
            || self
                .meeting_daemon
                .as_ref()
                .is_some_and(|d| !matches!(d.state(), meeting::MeetingState::Idle));
        if meeting {
            return Lease::Busy(BusyReason::Meeting);
        }
        if !state.is_idle()
            || self.transcription_task.is_some()
            || !self.eager_chunk_tasks.is_empty()
        {
            return Lease::Busy(BusyReason::Dictation);
        }
        if self.config.on_demand_loading() {
            self.note_activity();
            return Lease::Load(Box::new(self.config.clone()));
        }
        if self.config.engine == crate::config::TranscriptionEngine::Whisper {
            return match self
                .model_manager
                .as_mut()
                .map(|mm| mm.resident_transcriber())
            {
                Some(Ok(Some(engine))) => {
                    self.note_activity();
                    Lease::Ready(engine)
                }
                Some(Ok(None)) | None => {
                    self.note_activity();
                    Lease::Load(Box::new(self.config.clone()))
                }
                Some(Err(e)) => Lease::Unavailable(e.to_string()),
            };
        }
        self.note_activity();
        match self.transcriber_preloaded.clone() {
            Some(engine) => Lease::Ready(engine),
            None => Lease::Load(Box::new(self.config.clone())),
        }
    }

    /// An API transcription panicked inside the engine: discard the
    /// instances it may have left inconsistent, as after a dictation panic
    /// (#643). The next dictation or request loads a clean one.
    fn discard_engine_after_api_panic(&mut self) {
        let dropped = self
            .model_manager
            .as_mut()
            .map_or(0, |mm| mm.drop_loaded_models());
        let preloaded = self.transcriber_preloaded.take().is_some();
        if dropped > 0 || preloaded {
            tracing::warn!(
                "Discarded the loaded model after the engine panicked in an API request; \
                 the next transcription reloads it"
            );
        }
    }

    pub async fn run(&mut self) -> Result<()> {
        tracing::info!("Starting voxtype daemon");

        if !self.config.output.auto_submit_apps.is_empty() && !window::compositor_supported() {
            tracing::warn!(
                "[output.auto_submit_apps] is configured but no supported compositor was \
                 detected (HYPRLAND_INSTANCE_SIGNATURE, SWAYSOCK, or NIRI_SOCKET is not set \
                 in the daemon's environment), so the rules will not apply. If voxtype runs \
                 as a systemd user service, import the variable from your compositor: \
                 systemctl --user import-environment HYPRLAND_INSTANCE_SIGNATURE"
            );
        }

        // Single-instance flock(2) lock before anything else. Holding the
        // binding keeps the exclusive lock for run()'s lifetime; Drop removes
        // the lockfile cleanly, and the kernel releases flock(2) immediately
        // on crash or _exit (even if the process becomes an unreaped zombie).
        let _instance_lock = acquire_instance_lock(&Config::runtime_dir())?;

        // Before any model load: did the previous daemon die on the GPU?
        self.check_gpu_quarantine().await;

        // Check for leftover 1.x multi-binary/shim/systemd artifacts and
        // removed 1.x ONNX/quantization models before preloading.
        self.warn_on_legacy_1x_artifacts();
        let variant_mismatch_notified = self.warn_on_legacy_1x_models();
        #[cfg(target_os = "linux")]
        self.warn_on_missing_display_env();

        // On Omarchy, link the packaged Settings panel on first start and
        // rescan it after a package upgrade. Runs on its own thread; it never
        // blocks startup or fails the daemon.
        crate::setup::omarchy::spawn_auto_link(&self.config);

        // Everything else the config depends on (model, VAD model, output
        // tools, display env, OSD, meeting tools): one grouped notification
        // for errors, warnings to the log. Stats, PATH lookups and env reads
        // only, and before model loading so a missing model is reported
        // even though the load below then fails. `voxtype doctor` runs the
        // full set.
        crate::setup::doctor::startup_summary(&self.config).await;

        // Streaming dictation types characters at the cursor while the user is
        // still holding the PTT key. On Wayland compositors backed by libinput
        // (Hyprland, Sway, River) those synthetic key events clobber the held-
        // key state tracker, so the physical key release never fires bindrd and
        // the daemon gets stuck in streaming. Force toggle activation when
        // streaming is enabled and a compositor binding, not the built-in
        // evdev listener, sees the release (see
        // `streaming_requires_toggle_activation`).
        // The user's config file is left untouched; this override only applies
        // to the running daemon.
        if self.config.streaming_requires_toggle_activation()
            && output::supports_streaming(&self.config.output)
            && self.config.hotkey.mode == crate::config::ActivationMode::PushToTalk
        {
            tracing::warn!(
                "Streaming transcription requires toggle activation, not push-to-talk. \
                 Auto-promoting [hotkey] mode from push_to_talk to toggle for this session. \
                 Streaming output types characters at the cursor while you dictate; if your \
                 PTT key is held during typing, libinput-based compositors (Hyprland, Sway, \
                 River) lose track of the held-key state and the release event never fires. \
                 Set [hotkey] mode = \"toggle\" to silence this warning, or set \
                 [output] streaming_commit = \"on_stop\" to keep push-to-talk: it types \
                 nothing until you stop."
            );
            self.config.hotkey.mode = crate::config::ActivationMode::Toggle;
        }

        // Drop a previous daemon's unfinished recording: its overrides,
        // triggers and state word. Must stay between the instance lock above
        // and write_pid_file below.
        clear_previous_daemon_files(&Config::runtime_dir(), self.state_file_path.as_deref());
        // The GGUF worker rewrites this once it has bound a backend; a report
        // from a previous daemon must not describe this one.
        let _ =
            std::fs::remove_file(Config::runtime_dir().join(crate::status_json::GGUF_STATUS_FILE));
        let _ = std::fs::remove_file(
            Config::runtime_dir().join(crate::status_json::NATIVE_STATUS_FILE),
        );

        // Clean up any stale meeting command files
        cleanup_meeting_files();

        // Mark any orphaned active meetings as completed
        // A meeting the previous daemon died in the middle of is carried on,
        // not marked interrupted.
        self.meeting_resume = self.find_meeting_to_resume();
        cleanup_stale_meetings(
            &self.config,
            self.meeting_resume.as_ref().map(|plan| &plan.meeting_id),
        );
        if self.meeting_resume.is_none() {
            meeting::spool::discard(&meeting::spool::default_dir());
        }

        // A predecessor's acceleration state describes a model this daemon
        // has not loaded yet.
        crate::setup::accel::clear();

        // Write PID file for external control via signals
        self.pid_file_path = write_pid_file();

        // Set up signal handlers for external control
        let mut sigusr1 = signal(SignalKind::user_defined1()).map_err(|e| {
            crate::error::VoxtypeError::Config(format!("Failed to set up SIGUSR1 handler: {}", e))
        })?;
        let mut sigusr2 = signal(SignalKind::user_defined2()).map_err(|e| {
            crate::error::VoxtypeError::Config(format!("Failed to set up SIGUSR2 handler: {}", e))
        })?;
        let mut sigterm = signal(SignalKind::terminate()).map_err(|e| {
            crate::error::VoxtypeError::Config(format!("Failed to set up SIGTERM handler: {}", e))
        })?;

        // Ensure required directories exist
        Config::ensure_directories().map_err(|e| {
            crate::error::VoxtypeError::Config(format!("Failed to create directories: {}", e))
        })?;

        // Start the audio-level broadcaster for the OSD. Failure to bind
        // the socket is not fatal: the daemon still runs without an OSD
        // feed, and downstream code treats `level_hub == None` as "no OSD".
        let level_socket = audio::levels::default_socket_path();
        match audio::levels::LevelHub::start(level_socket.clone()).await {
            Ok(hub) => {
                tracing::info!("OSD audio level socket: {:?}", hub.socket_path());
                self.level_hub = Some(hub);
            }
            Err(e) => {
                tracing::warn!(
                    "Could not start OSD audio level socket at {:?}: {}",
                    level_socket,
                    e
                );
            }
        }

        // Spawn the OSD child if enabled and the level socket bound. Without
        // the socket the frontend has nothing to render, so skip the spawn
        // rather than burning a slot in the launcher's restart logic.
        let osd_active = if self.config.osd.enabled && self.level_hub.is_some() {
            self.spawn_osd()
        } else {
            "none"
        };
        osd::frontend::publish_active(&Config::runtime_dir(), osd_active);

        // History retention and compression: now, then once a day. Runs
        // whether or not history is on, so turning it off never leaves old
        // days past their retention.
        if self.history_maintenance.is_none() {
            self.history_maintenance = Some(crate::history::recorder::spawn_daily_maintenance(
                self.history.clone(),
            ));
        }

        // The single-instance lock is already held. Never register a duplicate tray.
        #[cfg(target_os = "linux")]
        if self.tray.is_none() {
            self.tray =
                crate::tray::TrayRuntime::start_for_daemon(&self.config, self.config_path.clone());
        }

        // Start the meeting-event broadcaster for the meeting HUD. Bound
        // unconditionally (like the audio level socket) regardless of
        // whether meeting mode is enabled in config, so a HUD can always
        // connect and simply see the idle snapshot when no meeting is
        // running. Failure to bind is not fatal.
        let meeting_socket = meeting::events::default_socket_path();
        match meeting::MeetingEventHub::start(meeting_socket.clone()).await {
            Ok(hub) => {
                tracing::info!("Meeting event socket: {:?}", hub.socket_path());
                self.meeting_hud.recording_notice = meeting::notice::pending();
                hub.update_snapshot(&self.meeting_hud);
                self.meeting_event_hub = Some(hub);
                self.announce_recoverable_meetings();
                self.notify_interrupted_meetings();
            }
            Err(e) => {
                tracing::warn!(
                    "Could not start meeting event socket at {:?}: {}",
                    meeting_socket,
                    e
                );
            }
        }

        // Offer to record calls as they start ([meeting.detect]). Held for
        // run()'s lifetime; dropping it stops the watcher.
        #[cfg(target_os = "linux")]
        let _meeting_detector =
            meeting::detect::runner::spawn_in_daemon(&self.config, self.config_path.clone());

        // Keep the calendar link's events fresh for meeting titles. It does
        // nothing until `voxtype meeting calendar set-ics` sets a link.
        let calendar_refresh = self.config.meeting.enabled.then(|| {
            tokio::spawn(meeting::calendar::refresh_forever(
                meeting::calendar::source::Store::new(
                    meeting::calendar::source::Store::default_dir(),
                ),
            ))
        });
        let _calendar_refresh = AbortOnDrop(calendar_refresh);

        crate::daemon_status::publish_version();

        tracing::info!("Output mode: {:?}", self.config.output.mode);

        // Log state file if configured
        if let Some(ref path) = self.state_file_path {
            tracing::info!("State file: {:?}", path);
        }

        // Warn about profile modifiers that reference undefined profiles. Runs
        // before either platform's hotkey listener is created so the warning
        // surfaces regardless of evdev/rdev backend.
        if self.config.hotkey.enabled {
            for (key_name, profile_name) in &self.config.hotkey.profile_modifiers {
                if self.config.get_profile(profile_name).is_none() {
                    tracing::warn!(
                        "Profile modifier {} references undefined profile '{}' — \
                         add a [profiles.{}] section to your config",
                        key_name,
                        profile_name,
                        profile_name
                    );
                }
            }
        }

        // Initialize hotkey listener (Linux: evdev, macOS: rdev)
        let hotkey_enabled = self.config.hotkey.enabled;
        #[cfg(target_os = "linux")]
        let mut hotkey_listener: Option<Box<dyn hotkey::HotkeyListener>> = if hotkey_enabled {
            let keys = self.config.hotkey.all_keys();
            if keys.len() == 1 {
                tracing::info!("Hotkey: {}", keys[0]);
            } else {
                tracing::info!("Hotkeys: {}", keys.join(", "));
            }
            let secondary_model = self.config.whisper.secondary_model.clone();
            Some(hotkey::create_listener(
                &self.config.hotkey,
                secondary_model,
            )?)
        } else {
            tracing::info!(
                "Built-in hotkey disabled, use 'voxtype record' commands or compositor keybindings"
            );
            None
        };

        #[cfg(target_os = "macos")]
        let mut hotkey_listener: Option<Box<dyn hotkey::HotkeyListener>> = if hotkey_enabled {
            let keys = self.config.hotkey.all_keys();
            if keys.len() == 1 {
                tracing::info!("Hotkey: {}", keys[0]);
            } else {
                tracing::info!("Hotkeys: {}", keys.join(", "));
            }
            for key in &keys {
                if let Some(issue) = crate::config::macos_hotkey_issue(key) {
                    tracing::warn!("{} {}", issue, crate::config::MACOS_HOTKEY_RECOMMENDATION);
                }
            }
            let secondary_model = self.config.whisper.secondary_model.clone();
            match hotkey::create_listener(&self.config.hotkey, secondary_model) {
                Ok(listener) => Some(listener),
                Err(e) => {
                    tracing::warn!(
                        "Failed to create hotkey listener: {}. {}",
                        e,
                        crate::config::MACOS_HOTKEY_RECOMMENDATION
                    );
                    None
                }
            }
        } else {
            tracing::info!(
                "Built-in hotkey disabled, use 'voxtype record' commands or compositor keybindings"
            );
            None
        };
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let hotkey_listener: Option<()> = {
            if hotkey_enabled {
                tracing::warn!(
                    "Built-in hotkey not supported on this platform, use 'voxtype record' commands"
                );
            }
            None
        };

        // Log default output chain (chain is created dynamically per-transcription to support overrides)
        let default_chain = output::create_output_chain(&self.config.output);
        tracing::debug!(
            "Default output chain: {}",
            default_chain
                .iter()
                .map(|o| o.name())
                .collect::<Vec<_>>()
                .join(" -> ")
        );
        drop(default_chain); // Not used; chain is created per-transcription

        // Initialize model manager for multi-model support (Whisper only)
        let mut model_manager = ModelManager::for_config(&self.config, self.config_path.clone());

        // A previous daemon's verdict on the model is not this one's.
        let _ = std::fs::remove_file(
            Config::runtime_dir().join(crate::status_json::MODEL_UNAVAILABLE_FILE),
        );

        // Nothing to dictate with yet: the first-run choice replaces the
        // model-failure notice.
        self.first_run.needed_at_startup = first_run::needs_choice(&self.config);

        if let Err(e) = crate::transcribe::check_whisper_gpu_at_startup(&self.config) {
            tracing::warn!(
                "{}. Not loading the model; the daemon will exit when a recording starts.",
                e
            );
            self.gpu_unavailable = Some(e);
        }

        // Pre-load transcription model if on_demand_loading is disabled
        if self.gpu_unavailable.is_none() && !self.config.on_demand_loading() {
            tracing::info!("Loading transcription model: {}", self.config.model_name());
            self.preload_at_startup(&mut model_manager, variant_mismatch_notified)
                .await;
        } else if self.gpu_unavailable.is_none() {
            tracing::info!("On-demand loading enabled, model will be loaded when recording starts");
        }
        if !self.model_failed_at_startup {
            let _ = std::fs::remove_file(Config::runtime_dir().join(STARTUP_FAILURE_MARKER));
        }

        // Log secondary model if configured
        if let Some(ref secondary) = self.config.whisper.secondary_model {
            tracing::info!("Secondary model configured: {}", secondary);
            if let Some(ref modifier) = self.config.hotkey.model_modifier {
                tracing::info!("Model modifier key: {}", modifier);
            }
        }

        self.model_manager = Some(model_manager);
        self.init_setups();
        self.warm_other_setup();
        self.offer_first_run_at_startup();

        // Start hotkey listener (if enabled)
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let mut hotkey_rx = if let Some(ref mut listener) = hotkey_listener {
            match listener.start() {
                Ok(rx) => {
                    // A keyboard opened: a later failure is news again.
                    #[cfg(target_os = "linux")]
                    hotkey::access::clear_notice(&hotkey::access::notice_marker_path());
                    Some(rx)
                }
                Err(e) => {
                    tracing::warn!("Failed to start hotkey listener: {}\n  Until then, use 'voxtype record' commands.", e);
                    // The daemon keeps running for `voxtype record`, so
                    // without this the built-in hotkey just does nothing.
                    // Notified once per install, not on every start: people
                    // who use compositor keybindings never needed it. The
                    // warning above is logged every time.
                    #[cfg(target_os = "linux")]
                    if let Some((title, body)) =
                        hotkey::access::notify_once(&e, &hotkey::access::notice_marker_path())
                    {
                        notification::send_status(title, &body, "normal", Lifetime::Millis(15000))
                            .await;
                    }
                    None
                }
            }
        } else {
            None
        };
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let mut hotkey_rx: Option<tokio::sync::mpsc::Receiver<HotkeyEvent>> = None;
        #[cfg(test)]
        if let Some(events) = self.test_hotkey_events.take() {
            hotkey_rx = Some(events);
        }

        // Local speech-to-text API ([api]). Held for the life of the loop;
        // the server asks this loop for the engine before every request.
        let (mut api_rx, _api_server) = self.start_api().await;

        // Current state
        let mut state = State::Idle;

        // Audio capture (created fresh for each recording)
        let mut audio_capture: Option<Box<dyn AudioCapture>> = None;

        // Recording timeout
        let max_duration = Duration::from_secs(self.config.audio.max_duration_secs as u64);

        let activation_mode = self.config.hotkey.mode;
        if hotkey_rx.is_some() {
            let mode_desc = match activation_mode {
                ActivationMode::PushToTalk => "hold to record, release to transcribe",
                ActivationMode::Toggle => "press to start/stop recording",
            };
            let keys = self.config.hotkey.all_keys();
            if keys.len() == 1 {
                tracing::info!("Listening for hotkey: {} ({})", keys[0], mode_desc);
            } else {
                tracing::info!("Listening for hotkeys: {} ({})", keys.join(", "), mode_desc);
            }
        }

        // Write initial state
        self.update_state("idle");

        // Main event loop
        // Cached transcriber for eager chunk processing during recording
        let mut eager_transcriber: Option<Arc<dyn Transcriber>> = None;

        // Streaming session locals (Some only while State::Streaming).
        let mut streaming_handle: Option<StreamHandle> = None;
        let mut streaming_session: Option<StreamingSession> = None;
        let mut streaming_chain: Option<Vec<Box<dyn TextOutput>>> = None;

        // Private synthetic session injection exercises the real select! stop
        // callers without an input device, capture device or provider factory.
        #[cfg(test)]
        if let Some((initial, selected, replacement, events)) = self.history_test_eager_loop.take()
        {
            state = initial;
            hotkey_rx = Some(events);
            audio_capture = self.history_test_capture.take();
            self.begin_osd_session(&state);
            self.history_test_capture = self.history_test_next_capture.take();
            if let Some(flag) = self.history_test_completion_observer.take() {
                self.eager_decoded = flag;
            }
            self.config.engine = crate::config::TranscriptionEngine::Soniox;
            self.transcriber_preloaded = Some(replacement);
            self.spawn_chunk_transcription(0, vec![0.2; 16000], selected.clone());
            eager_transcriber = Some(selected);
        }

        // Persistent poll timers for the recording and transcribing arms. A
        // `sleep()` arm is rebuilt every loop iteration, so it competes with
        // the unconditional 100ms poll below: both are due on the same tick,
        // select! picks one at random, and the loser starts over. That turned
        // the cancel check into a coin flip every 100ms (observed 0.1-0.5s
        // before a `record cancel` took effect). An Interval keeps its
        // deadline across iterations, so a missed tick fires on the next one.
        let mut recording_poll = tokio::time::interval(Duration::from_millis(100));
        recording_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // Whether the current recording was already warned that it is nearing
        // max_duration_secs. Re-arms whenever a recording is further than the
        // warning lead from the cap, so it needs no per-session reset.
        let mut cap_warned = false;
        let mut transcribing_poll = tokio::time::interval(Duration::from_millis(100));
        transcribing_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        // File triggers from the CLI (`meeting start`, `meeting stop`, sound
        // check, ...) wake the loop when they land in the runtime dir. They
        // used to be polled every 100ms, which woke an idle daemon ten times
        // a second (#1255).
        let mut triggers = crate::trigger_watch::TriggerWatch::new(&Config::runtime_dir());
        // Config directory changes wake the loop so `refresh_setups_when_idle`
        // picks up `[dictation]` flips and republishes `dictation_status.json`
        // without polling while idle.
        let mut config_watch = self
            .config_path
            .as_deref()
            .and_then(|p| p.parent())
            .map(|dir| {
                crate::trigger_watch::TriggerWatch::watch_or_poll(dir, Duration::from_secs(1))
            });
        // A running sound check samples its capture and watches its deadline
        // on this tick, the cadence it had on the old 100ms poll.
        let mut soundcheck_poll = tokio::time::interval(Duration::from_millis(100));
        soundcheck_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // Idle model eviction (#644), idle resident model unloading (#940), and
        // GPU quarantine expiry. Stays at 60s when `unload_after_idle_secs` is
        // off (0), or polls at half the timeout (clamped to 1..=60s) when set.
        let eviction_interval = match self.config.unload_after_idle_secs() {
            0 => Duration::from_secs(60),
            secs => Duration::from_secs((secs / 2).clamp(1, 60)),
        };
        let mut eviction_poll = tokio::time::interval(eviction_interval);
        eviction_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        if let Some(plan) = self.meeting_resume.take() {
            self.resume_crashed_meeting(plan).await;
        }

        // Push-to-talk events that arrived while a dictation was
        // transcribing, and the same events queued to run once it's done.
        let mut held_events: Vec<HotkeyEvent> = Vec::new();
        let mut replay_queue: std::collections::VecDeque<HotkeyEvent> = Default::default();

        loop {
            self.apply_pending_language(state.is_idle());
            self.refresh_setups_when_idle(state.is_idle());
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            if let Some(listener) = &hotkey_listener {
                listener.set_recording(state.is_recording());
            }
            let preview_deadline = self
                .streaming_preview
                .as_ref()
                .and_then(crate::output::preview::PreviewFile::flush_deadline);
            let warm_capture_deadline = self.warm_capture_deadline();
            tokio::select! {
                // A throttled streaming preview update, once its interval
                // has passed, so the newest words always land.
                _ = async {
                    match preview_deadline {
                        Some(at) => tokio::time::sleep_until(at.into()).await,
                        None => std::future::pending().await,
                    }
                }, if preview_deadline.is_some() => {
                    if let Some(preview) = self.streaming_preview.as_mut() {
                        preview.flush();
                    }
                }

                Some(language) = async {
                    #[cfg(target_os = "linux")]
                    if let Some(tray) = &mut self.tray { return tray.next_language().await; }
                    std::future::pending::<Option<&'static str>>().await
                } => {
                    match self.queue_language(language) {
                        Ok(()) => {
                            #[cfg(target_os = "linux")]
                            if let (Some(tray), Some(next)) = (&self.tray, &self.pending_language) {
                                let mut menu = crate::language_selection::LanguageMenu::for_config(next);
                                menu.explanation = "Saved: applies to the next dictation, not the current utterance".into();
                                tray.update_language(menu);
                            }
                        }
                        Err(error) => {
                            tracing::warn!(%error, "Tray language selection failed");
                            #[cfg(target_os = "linux")]
                            if let Some(tray) = &self.tray {
                                let mut menu = crate::language_selection::LanguageMenu::for_config(
                                    self.pending_language.as_ref().unwrap_or(&self.config));
                                menu.explanation = format!("Language change failed: {error}");
                                tray.update_language(menu);
                            }
                            send_notification("Voxtype: Language change failed", &error,
                                self.config.output.notification.show_engine_icon, self.config.engine,
                                &self.config.output.notification.urgency).await;
                        }
                    }
                }
                Some(event) = self.first_run.rx.recv() => {
                    self.handle_first_run_event(event, state.is_idle()).await;
                }
                // Handle hotkey events (only if hotkey listener is enabled)
                Some(hotkey_event) = async {
                    if let Some(event) = replay_queue.pop_front() {
                        return Some(event);
                    }
                    match &mut hotkey_rx {
                        Some(rx) => rx.recv().await,
                        None => std::future::pending().await,
                    }
                } => {
                    match (hotkey_event, activation_mode) {
                        // === PUSH-TO-TALK MODE ===
                        (HotkeyEvent::Pressed { model_override, profile_override }, ActivationMode::PushToTalk) => {
                            tracing::debug!("Received HotkeyEvent::Pressed (push-to-talk), state.is_idle() = {}, model_override = {:?}, profile_override = {:?}",
                                state.is_idle(), model_override, profile_override);
                            self.hotkey_down = true;
                            if matches!(state, State::Transcribing { .. })
                                && self.pipelines_dictation()
                            {
                                if self.standby_capture.is_none() {
                                    match self.start_recording_capture(false).await {
                                        Ok(capture) => self.standby_capture = Some(capture),
                                        Err(()) => {
                                            tracing::debug!(
                                                "Queued push-to-talk standby capture didn't start"
                                            );
                                            continue;
                                        }
                                    }
                                }
                                tracing::debug!("Busy transcribing; recording queued on standby capture");
                                held_events.push(HotkeyEvent::Pressed { model_override, profile_override });
                                continue;
                            }
                            if state.is_idle() {
                                let profile = profile_override.clone().or_else(peek_profile_override);
                                self.select_setup_for_recording(profile.as_deref()).await;
                                if !self.accept_model_override(model_override.as_deref()).await {
                                    continue;
                                }
                                self.exit_if_gpu_unavailable().await?;
                                // Write profile override file if a profile modifier was held
                                if let Some(ref profile_name) = profile_override {
                                    write_profile_override(profile_name);
                                }

                                tracing::info!("Recording started");
                                #[cfg(target_os = "linux")]
                                if self.config.output.wait_for_modifier_release {
                                    crate::output::modifier_guard::prefetch();
                                }

                                // Prepare model for transcription
                                self.prepare_for_recording(model_override.as_deref());

                                // Pause or duck playback before either capture path opens
                                // the microphone.
                                self.suppress_recording_media().await;

                                // Try streaming first; fall through to batch if the engine
                                // doesn't support streaming or setup fails.
                                if self.try_start_streaming(
                                    &mut state,
                                    &mut audio_capture,
                                    &mut streaming_handle,
                                    &mut streaming_session,
                                    &mut streaming_chain,
                                    model_override.clone(),
                                    false,
                                ).await {
                                    tracing::info!("Streaming session started (push-to-talk)");
                                    self.stop_standby_capture().await;
                                } else {
                                    // Create and start audio capture
                                    tracing::debug!("Creating audio capture with device: {}", self.config.audio.device);
                                    let capture = match self.standby_capture.take() {
                                        Some(capture) => {
                                            tracing::debug!("Recording on the standby capture");
                                            Ok(capture)
                                        }
                                        None => self.start_recording_capture(false).await,
                                    };
                                    match capture {
                                        Ok(capture) => {
                                            tracing::debug!("Audio capture started successfully");
                                            audio_capture = Some(capture);

                                            // Use EagerRecording state if eager processing is enabled
                                            if self.config.eager_enabled() {
                                                tracing::info!("Using eager input processing");
                                                state = State::EagerRecording {
                                                    started_at: std::time::Instant::now(),
                                                    model_override: model_override.clone(),
                                                    accumulated_audio: Vec::new(),
                                                    chunks_sent: 0,
                                                    chunk_results: Vec::new(),
                                                    tasks_in_flight: 0,
                                                };
                                            } else {
                                                state = State::Recording {
                                                    started_at: std::time::Instant::now(),
                                                    model_override: model_override.clone(),
                                                };
                                            }
                                            self.update_state("recording");
                                            self.begin_osd_session(&state);
                                            self.play_feedback(SoundEvent::RecordingStart);

                                            // After capture has started, so the notification
                                            // round trip does not delay the microphone.
                                            if self.config.output.notification.on_recording_start {
                                                send_notification_with_lifetime("Push to Talk Active", "Recording...", self.config.output.notification.show_engine_icon, self.config.engine, &self.config.output.notification.urgency, Lifetime::UntilClosed).await;
                                            }

                                            // Run pre-recording hook (e.g., enter compositor submap for cancel)
                                            if let Some(cmd) = &self.config.output.pre_recording_command {
                                                if let Err(e) = output::run_hook(cmd, "pre_recording").await {
                                                    tracing::warn!("{}", e);
                                                }
                                            }

                                            // Remember which window the user started in, so
                                            // text output can return focus to it
                                            // (output.return_to_start_window).
                                            self.pin_start_window().await;
                                        }
                                        Err(()) => {
                                            // Helper already logged and played the error sound.
                                            #[cfg(target_os = "linux")]
                                            crate::output::modifier_guard::discard_prefetched();
                                            self.restore_recording_media();
                                            self.discard_recording_profile();
                                        }
                                    }
                                }
                            }
                        }

                        (HotkeyEvent::Released, ActivationMode::PushToTalk) => {
                            tracing::debug!("Received HotkeyEvent::Released (push-to-talk), state.is_recording() = {}", state.is_recording());
                            self.hotkey_down = false;
                            if matches!(state, State::Transcribing { .. })
                                && held_events.iter().any(|e| matches!(e, HotkeyEvent::Pressed { .. }))
                            {
                                held_events.push(HotkeyEvent::Released);
                                continue;
                            }
                            self.flush_deferred_output().await;
                            if state.is_streaming() {
                                self.request_streaming_stop(
                                    &mut audio_capture,
                                    &mut streaming_chain,
                                    true,
                                )
                                .await;
                            } else if let State::Recording { model_override, .. } = &state {
                                let model_override = model_override.clone();

                                self.start_transcription_task(
                                    &mut state,
                                    &mut audio_capture,
                                    model_override,
                                ).await;
                            } else if state.is_eager_recording() {
                                self.stop_eager_recording(
                                    &mut state,
                                    &mut audio_capture,
                                    &mut eager_transcriber,
                                    None,
                                )
                                .await;
                            }
                        }

                        // === TOGGLE MODE ===
                        (HotkeyEvent::Pressed { model_override, profile_override }, ActivationMode::Toggle) => {
                            tracing::debug!("Received HotkeyEvent::Pressed (toggle), state.is_idle() = {}, state.is_recording() = {}, model_override = {:?}, profile_override = {:?}",
                                state.is_idle(), state.is_recording(), model_override, profile_override);

                            if state.is_idle() {
                                let profile = profile_override.clone().or_else(peek_profile_override);
                                self.select_setup_for_recording(profile.as_deref()).await;
                                if !self.accept_model_override(model_override.as_deref()).await {
                                    continue;
                                }
                                self.exit_if_gpu_unavailable().await?;
                                // Write profile override file if a profile modifier was held
                                if let Some(ref profile_name) = profile_override {
                                    write_profile_override(profile_name);
                                }

                                // Start recording
                                tracing::info!("Recording started (toggle mode)");
                                #[cfg(target_os = "linux")]
                                if self.config.output.wait_for_modifier_release {
                                    crate::output::modifier_guard::prefetch();
                                }

                                // Prepare model for transcription
                                self.prepare_for_recording(model_override.as_deref());

                                self.suppress_recording_media().await;

                                if self.try_start_streaming(
                                    &mut state,
                                    &mut audio_capture,
                                    &mut streaming_handle,
                                    &mut streaming_session,
                                    &mut streaming_chain,
                                    model_override.clone(),
                                    false,
                                ).await {
                                    tracing::info!("Streaming session started (toggle)");
                                } else {
                                    match self.start_recording_capture(false).await {
                                        Ok(capture) => {
                                            audio_capture = Some(capture);

                                            // Use EagerRecording state if eager processing is enabled
                                            if self.config.eager_enabled() {
                                                tracing::info!("Using eager input processing");
                                                state = State::EagerRecording {
                                                    started_at: std::time::Instant::now(),
                                                    model_override: model_override.clone(),
                                                    accumulated_audio: Vec::new(),
                                                    chunks_sent: 0,
                                                    chunk_results: Vec::new(),
                                                    tasks_in_flight: 0,
                                                };
                                            } else {
                                                state = State::Recording {
                                                    started_at: std::time::Instant::now(),
                                                    model_override: model_override.clone(),
                                                };
                                            }
                                            self.update_state("recording");
                                            self.begin_osd_session(&state);
                                            self.play_feedback(SoundEvent::RecordingStart);

                                            // After capture has started, so the notification
                                            // round trip does not delay the microphone.
                                            if self.config.output.notification.on_recording_start {
                                                send_notification_with_lifetime("Recording Started", "Press hotkey again to stop", self.config.output.notification.show_engine_icon, self.config.engine, &self.config.output.notification.urgency, Lifetime::UntilClosed).await;
                                            }

                                            // Run pre-recording hook (e.g., enter compositor submap for cancel)
                                            if let Some(cmd) = &self.config.output.pre_recording_command {
                                                if let Err(e) = output::run_hook(cmd, "pre_recording").await {
                                                    tracing::warn!("{}", e);
                                                }
                                            }

                                            // Remember which window the user started in, so
                                            // text output can return focus to it
                                            // (output.return_to_start_window).
                                            self.pin_start_window().await;
                                        }
                                        Err(()) => {
                                            // Helper already logged and played the error sound.
                                            #[cfg(target_os = "linux")]
                                            crate::output::modifier_guard::discard_prefetched();
                                            self.restore_recording_media();
                                            self.discard_recording_profile();
                                        }
                                    }
                                }
                            } else if state.is_streaming() {
                                self.request_streaming_stop(
                                    &mut audio_capture,
                                    &mut streaming_chain,
                                    false,
                                )
                                .await;
                            } else if let State::Recording { model_override: current_model_override, .. } = &state {
                                let model_override = current_model_override.clone();

                                // Stop recording and start transcription
                                self.start_transcription_task(
                                    &mut state,
                                    &mut audio_capture,
                                    model_override,
                                ).await;
                            } else if state.is_eager_recording() {
                                self.stop_eager_recording(
                                    &mut state,
                                    &mut audio_capture,
                                    &mut eager_transcriber,
                                    None,
                                )
                                .await;
                            }
                        }

                        (HotkeyEvent::Released, ActivationMode::Toggle) => {
                            // In toggle mode, we ignore key release events
                            tracing::trace!("Ignoring HotkeyEvent::Released in toggle mode");
                        }

                        // === PASTE-LAST KEY (works in both modes) ===
                        (HotkeyEvent::PasteLast, _) => {
                            if state.is_idle() {
                                self.paste_last_dictation();
                            } else {
                                tracing::debug!("Ignoring the paste-last key while a dictation is in progress");
                            }
                        }

                        // === CANCEL KEY (both modes) and min_hold tap ===
                        // A too-short tap discards a recording like the cancel
                        // key, but must NOT abort an in-flight transcription of
                        // a previous dictation; the guard arm below swallows it.
                        (HotkeyEvent::TooShort, _)
                            if matches!(state, State::Transcribing { .. }) =>
                        {
                            self.hotkey_down = false;
                            if !held_events.is_empty() {
                                held_events.clear();
                                self.stop_standby_capture().await;
                            }
                            self.flush_deferred_output().await;
                            tracing::trace!(
                                "Too-short tap during transcription: ignored \
                                 (does not abort the in-flight result)"
                            );
                        }

                        (cancel_or_tap @ (HotkeyEvent::Cancel | HotkeyEvent::TooShort), _) => {
                            tracing::debug!("Received hotkey event: {:?}", cancel_or_tap);
                            self.hotkey_down = false;
                            // Cancelling a recording queued behind a
                            // transcription drops that recording, not the
                            // dictation being transcribed.
                            if !held_events.is_empty() {
                                held_events.clear();
                                self.stop_standby_capture().await;
                                continue;
                            }
                            self.flush_deferred_output().await;
                            self.stop_standby_capture().await;
                            self.cancel_requested_session_with_recovery(
                                &mut state,
                                &mut audio_capture,
                                &mut streaming_handle,
                                &mut streaming_session,
                                &mut streaming_chain,
                                &mut eager_transcriber,
                                matches!(cancel_or_tap, HotkeyEvent::Cancel),
                            )
                            .await;
                        }
                    }
                }

                // Check for recording timeout and cancel requests
                _ = recording_poll.tick(), if state.is_recording() => {
                    // Check for cancel request first
                    if check_cancel_requested() {
                        self.cancel_requested_session(
                            &mut state,
                            &mut audio_capture,
                            &mut streaming_handle,
                            &mut streaming_session,
                            &mut streaming_chain,
                            &mut eager_transcriber,
                        ).await;
                        continue;
                    }

                    // Populate eager transcriber cache on first poll
                    if eager_transcriber.is_none() && state.is_eager_recording() {
                        let model_override = match &state {
                            State::EagerRecording { model_override, .. } => model_override.clone(),
                            _ => None,
                        };
                        eager_transcriber = self
                            .select_eager_transcriber(model_override.as_deref())
                            .await;
                    }

                    if let State::EagerRecording {
                        accumulated_audio,
                        chunks_sent,
                        chunk_results,
                        tasks_in_flight,
                        ..
                    } = &mut state
                    {
                        if let Some(ref mut capture) = audio_capture {
                            let new_samples = capture.get_samples().await;
                            if !new_samples.is_empty() {
                                accumulated_audio.extend(new_samples);
                            }
                        }

                        if let Some(ref transcriber) = eager_transcriber {
                            let transcriber = transcriber.clone();
                            self.process_eager_chunks(
                                accumulated_audio,
                                chunks_sent,
                                tasks_in_flight,
                                &transcriber,
                            );
                        }

                        let completed = self.poll_chunk_tasks().await;
                        if !completed.is_empty() {
                            *tasks_in_flight = tasks_in_flight.saturating_sub(completed.len());
                            chunk_results.extend(completed);
                        }
                    }

                    if state.is_streaming() {
                        self.announce_idle_stop().await;
                    }

                    // Silence-based auto-stop for external-trigger
                    // (wake-word) sessions. Checked from this tick rather
                    // than a standalone sleep arm: `loop { select! }` rebuilds
                    // every arm future each iteration, so a 300 ms sleep arm
                    // here was permanently starved by this same 100 ms tick
                    // and never fired. 100 ms granularity is plenty for a
                    // multi-second threshold.
                    if self.is_external_trigger && state.is_recording() {
                        if let Some(tracker) = &self.silence_tracker {
                            if let Some(timeout_secs) =
                                self.config.audio.external_trigger_silence_timeout_secs
                            {
                                let elapsed = tracker.silence_elapsed().await;
                                if elapsed.as_secs_f32() >= timeout_secs {
                                    tracing::info!(
                                        "Silence timeout ({:.1}s >= {:.1}s), auto-stopping",
                                        elapsed.as_secs_f32(),
                                        timeout_secs
                                    );
                                    self.history_note(|p| {
                                        p.entry.ended_by = crate::history::EndedBy::Silence
                                    });
                                    self.stop_active_recording(&mut state, &mut audio_capture, &mut streaming_chain, &mut eager_transcriber)
                                    .await;
                                    continue;
                                }
                            }
                        }
                    }

                    // Check for recording timeout. Skip entirely for streaming
                    // — streaming sessions are user-terminated via toggle, so
                    // the safety limit only applies to batch recording.
                    if state.is_streaming() {
                        // No-op: streaming has no hard duration limit.
                        // The user controls session length via toggle.
                    } else {
                        if let (true, Some(elapsed)) =
                            (audio_capture.is_some(), state.recording_duration())
                        {
                            match cap_warning_due(elapsed, max_duration) {
                                Some(left) if !cap_warned => {
                                    cap_warned = true;
                                    self.warn_recording_cap(left, max_duration).await;
                                }
                                Some(_) => {}
                                None => cap_warned = false,
                            }
                        }

                        let timeout_fired = audio_capture.is_some()
                            && state.recording_duration().is_some_and(|d| d > max_duration);
                        if timeout_fired {
                            self.osd_limit_reached = true;
                            // A hard-capped session is ending on voxtype's own
                            // initiative (not the caller's `record stop`) — end
                            // it as an external-trigger session so the caller is
                            // told, and the silence tracker is disarmed.
                            self.end_external_session(state.is_recording()).await;

                            tracing::warn!(
                                "Recording timeout ({:.0}s limit), transcribing captured audio",
                                max_duration.as_secs_f32()
                            );

                            let model_override = match &state {
                                State::Recording { model_override, .. } => model_override.clone(),
                                State::EagerRecording { model_override, .. } => {
                                    model_override.clone()
                                }
                                _ => None,
                            };

                            if state.is_eager_recording() {
                                self.stop_eager_recording(
                                    &mut state,
                                    &mut audio_capture,
                                    &mut eager_transcriber,
                                    Some(max_duration),
                                )
                                .await;
                            } else {
                                for (_, task) in self.eager_chunk_tasks.drain(..) {
                                    task.abort();
                                }

                                // After the "Recording Stopped" notification this
                                // posts, so it is not replaced by that one.
                                if self
                                    .start_transcription_task(
                                        &mut state,
                                        &mut audio_capture,
                                        model_override,
                                    )
                                    .await
                                {
                                    self.notify_recording_capped(max_duration).await;
                                }
                            }
                        }
                    }
                }

                // Handle SIGUSR1 - start recording (for compositor keybindings)
                _ = sigusr1.recv() => {
                    tracing::debug!("Received SIGUSR1 (start recording)");
                    let start_request = StartRequest::read();
                    // A `record cancel` sent just before this start is still
                    // waiting for its poll tick. Apply it first so commands
                    // take effect in the order they were issued; otherwise
                    // this start lands on the still-live session and is lost.
                    if cancel_applies_to(&state) && check_cancel_requested() {
                        self.cancel_requested_session(
                            &mut state,
                            &mut audio_capture,
                            &mut streaming_handle,
                            &mut streaming_session,
                            &mut streaming_chain,
                            &mut eager_transcriber,
                        ).await;
                    }
                    if !state.is_idle() {
                        tracing::info!(
                            "Ignoring start request: daemon is {} (stop or cancel it first)",
                            state
                        );
                    } else if self.start_request_predates_idle(start_request.issued_at) {
                        // Sent while the last dictation was still being
                        // typed or pasted; the event loop only got to it
                        // now. Treat it as the busy daemon would have.
                        tracing::info!(
                            "Ignoring start request sent while the previous dictation was still being delivered"
                        );
                    } else {
                        // Read model override from file (set by `voxtype record start --model X`)
                        let model_override = read_model_override();
                        self.select_setup_for_recording(peek_profile_override().as_deref()).await;
                        if !self.accept_model_override(model_override.as_deref()).await {
                            continue;
                        }
                        self.exit_if_gpu_unavailable().await?;
                        tracing::info!("Recording started (external trigger), model_override = {:?}", model_override);
                        #[cfg(target_os = "linux")]
                        if self.config.output.wait_for_modifier_release {
                            crate::output::modifier_guard::prefetch();
                        }

                        // Prepare model for transcription
                        self.prepare_for_recording(model_override.as_deref());

                        self.suppress_recording_media().await;

                        // A start request scopes the stale-cancel check to
                        // this start; hotkey starts carry none.
                        self.start_request = start_request.issued_at;
                        if self.try_start_streaming(
                            &mut state,
                            &mut audio_capture,
                            &mut streaming_handle,
                            &mut streaming_session,
                            &mut streaming_chain,
                            model_override.clone(),
                            true,
                        ).await {
                            tracing::info!("Streaming session started (SIGUSR1)");
                        } else {
                            match self.start_recording_capture(true).await {
                                Ok(capture) => {
                                    audio_capture = Some(capture);

                                    // Use EagerRecording state if eager processing is enabled
                                    if self.config.eager_enabled() {
                                        tracing::info!("Using eager input processing");
                                        state = State::EagerRecording {
                                            started_at: std::time::Instant::now(),
                                            model_override,
                                            accumulated_audio: Vec::new(),
                                            chunks_sent: 0,
                                            chunk_results: Vec::new(),
                                            tasks_in_flight: 0,
                                        };
                                    } else {
                                        state = State::Recording {
                                            started_at: std::time::Instant::now(),
                                            model_override,
                                        };
                                    }
                                    self.update_state("recording");
                                    self.begin_osd_session(&state);
                                    self.play_feedback(SoundEvent::RecordingStart);

                                    // After capture has started, so the notification
                                    // round trip does not delay the microphone.
                                    if self.config.output.notification.on_recording_start {
                                        send_notification_with_lifetime("Recording Started", "External trigger", self.config.output.notification.show_engine_icon, self.config.engine, &self.config.output.notification.urgency, Lifetime::UntilClosed).await;
                                    }

                                    // Run pre-recording hook (e.g., enter compositor submap for cancel)
                                    if let Some(cmd) = &self.config.output.pre_recording_command {
                                        if let Err(e) = output::run_hook(cmd, "pre_recording").await {
                                            tracing::warn!("{}", e);
                                        }
                                    }

                                    // Remember which window the user started in, so
                                    // text output can return focus to it
                                    // (output.return_to_start_window).
                                    self.pin_start_window().await;
                                }
                                Err(()) => {
                                    // Helper already logged and played the error sound.
                                    #[cfg(target_os = "linux")]
                                    crate::output::modifier_guard::discard_prefetched();
                                    self.restore_recording_media();
                                }
                            }
                        }
                        self.start_request = None;
                    }
                }

                // Handle SIGUSR2 - stop recording (for compositor keybindings)
                _ = sigusr2.recv() => {
                    tracing::debug!("Received SIGUSR2 (stop recording)");
                    // Same ordering rule as SIGUSR1: a cancel issued before
                    // this stop discards the recording instead of the stop
                    // transcribing it.
                    if cancel_applies_to(&state) && check_cancel_requested() {
                        self.cancel_requested_session(
                            &mut state,
                            &mut audio_capture,
                            &mut streaming_handle,
                            &mut streaming_session,
                            &mut streaming_chain,
                            &mut eager_transcriber,
                        ).await;
                    }
                    self.stop_active_recording(&mut state, &mut audio_capture, &mut streaming_chain, &mut eager_transcriber).await;
                }

                // Handle transcription task completion
                result = async {
                    match self.transcription_task.as_mut() {
                        Some(task) => task.await,
                        None => std::future::pending().await,
                    }
                }, if self.transcription_task.is_some() => {
                    self.transcription_task = None;
                    self.handle_transcription_result(&mut state, result).await;
                    if held_events.is_empty() {
                        self.stop_standby_capture().await;
                    }
                    replay_queue.extend(held_events.drain(..));
                }

                Some(report) = async {
                    match self.dead_input_rx.as_mut() {
                        Some(receiver) => receiver.recv().await,
                        None => std::future::pending().await,
                    }
                }, if self.dead_input_rx.is_some() && state.is_recording() => {
                    self.abort_recording_dead_input(
                        report,
                        &mut state,
                        &mut audio_capture,
                        &mut streaming_handle,
                        &mut streaming_session,
                        &mut streaming_chain,
                        &mut eager_transcriber,
                    )
                    .await;
                }

                // Streaming event pump (active only while State::Streaming).
                event = async {
                    match streaming_handle.as_mut() {
                        Some(h) => h.events.recv().await,
                        None => std::future::pending().await,
                    }
                }, if state.is_streaming() && streaming_handle.is_some() => {
                    self.handle_streaming_event(
                        event,
                        &mut state,
                        &mut audio_capture,
                        &mut streaming_handle,
                        &mut streaming_session,
                        &mut streaming_chain,
                    )
                    .await;
                }

                _ = async {
                    match self.streaming_stop_deadline {
                        Some(deadline) => tokio::time::sleep_until(deadline).await,
                        None => std::future::pending().await,
                    }
                }, if state.is_streaming() && self.streaming_stop_deadline.is_some() => {
                    tracing::warn!("Streaming backend did not finish before the daemon stop deadline");
                    self.end_streaming(
                        &mut state,
                        &mut audio_capture,
                        &mut streaming_handle,
                        &mut streaming_session,
                        &mut streaming_chain,
                        StreamingEndReason::Failed(None),
                    ).await;
                }

                // Check for cancel during transcription
                _ = transcribing_poll.tick(), if matches!(state, State::Transcribing { .. }) => {
                    if check_cancel_requested() {
                        // Cancelled: drop the pinned start window without
                        // re-focusing it.
                        self.pinned_start_window = None;
                        held_events.clear();
                        self.stop_standby_capture().await;
                        self.cancel_requested_session(
                            &mut state,
                            &mut audio_capture,
                            &mut streaming_handle,
                            &mut streaming_session,
                            &mut streaming_chain,
                            &mut eager_transcriber,
                        ).await;
                    }
                }

                // Evict idle models, expire stale cancel-recovery buffers, unload
                // resident local models after `unload_after_idle_secs` (#940),
                // and check GPU quarantine expiry, only while idle: unloading a
                // model out from under a recording would be worse than holding
                // it (#644, #1255, #1193).
                _ = eviction_poll.tick(), if matches!(state, State::Idle) && (self.model_manager.is_some() || self.gpu_quarantined_at_start || self.cancelled_take.is_occupied() || self.config.unload_after_idle_secs() > 0) => {
                    if self.cancelled_take.purge_if_expired_at(Instant::now()) {
                        tracing::debug!("Expired cancelled dictation recovery buffer cleared");
                    }
                    if let Some(ref mut mm) = self.model_manager {
                        mm.evict_idle_models();
                    }
                    self.maybe_unload_idle_models(&state);
                    // A short GPU quarantine has run out: models loaded on
                    // the CPU because of it load again on the GPU.
                    if self.gpu_quarantined_at_start
                        && crate::gpu_quarantine::verdict().allows_gpu()
                    {
                        self.gpu_quarantined_at_start = false;
                        if let Some(ref mut mm) = self.model_manager {
                            let dropped = mm.drop_loaded_models();
                            tracing::info!(
                                "GPU quarantine is over; {} model(s) reload on the GPU",
                                dropped
                            );
                        }
                    }
                }

                // === MEETING MODE HANDLERS ===

                // A meeting or `record recover` command (file-based IPC) may have landed.
                _ = triggers.changed() => {
                    if check_recover_requested() {
                        self.recover_cancelled_take(&mut state).await;
                    }
                    self.handle_meeting_triggers().await;
                }

                // Config file directory changed: wake so the loop refreshes
                // dictation setups and publishes `dictation_status.json`.
                _ = async {
                    match config_watch.as_mut() {
                        Some(w) => w.changed().await,
                        None => std::future::pending().await,
                    }
                }, if config_watch.is_some() => {
                    self.check_warm_capture_config_changed(state.is_idle()).await;
                }

                // Tear down the warm microphone stream when its window expires (#1191).
                _ = async {
                    match warm_capture_deadline {
                        Some(deadline) => tokio::time::sleep_until(deadline).await,
                        None => std::future::pending().await,
                    }
                }, if warm_capture_deadline.is_some() => {
                    self.teardown_warm_capture("warm_mic_secs window expired").await;
                }

                _ = soundcheck_poll.tick(), if self.meeting_soundcheck.is_some() => {
                    self.tick_soundcheck().await;
                }

                // Process meeting audio chunks
                _ = tokio::time::sleep(Duration::from_millis(50)), if self.meeting_active() => {
                    // The 100ms polling branch is starved by this faster one
                    // while a meeting records, so every meeting trigger is
                    // handled here too. A start that went unread here used to
                    // sit on disk and begin a second meeting the moment this
                    // one stopped.
                    if check_recover_requested() {
                        self.recover_cancelled_take(&mut state).await;
                    }
                    if self.handle_meeting_triggers().await {
                        continue;
                    }

                    // Get samples from dual audio capture
                    if let Some(ref mut capture) = self.meeting_audio_capture {
                        let dual_samples = capture.get_samples().await;
                        let liveness = self
                            .meeting_aec_liveness
                            .as_mut()
                            .map(|check| check.feed(&dual_samples.mic));
                        self.meeting_samples_arrived(dual_samples.mic, dual_samples.loopback);
                        match liveness {
                            Some(audio::echo_cancel::Liveness::Alive) => {
                                self.meeting_aec_liveness = None;
                            }
                            Some(audio::echo_cancel::Liveness::Silent) => {
                                self.leave_silent_echo_canceller().await;
                            }
                            _ => {}
                        }

                        self.process_buffered_meeting_audio(false).await;
                    }

                    // Check meeting timeout
                    if self.config.meeting.max_duration_mins > 0 {
                        if let Some(ref daemon) = self.meeting_daemon {
                            if let Some(duration) = daemon.state().elapsed() {
                                let max_duration = Duration::from_secs(
                                    self.config.meeting.max_duration_mins as u64 * 60
                                );
                                if duration > max_duration {
                                    tracing::warn!("Meeting timeout ({} min limit), stopping",
                                        self.config.meeting.max_duration_mins);
                                    if let Err(e) = self.stop_meeting().await {
                                        tracing::error!("Failed to stop meeting after timeout: {}", e);
                                    }
                                }
                            }
                        }
                    }
                }

                // Handle meeting events
                event = async {
                    match self.meeting_event_rx.as_mut() {
                        Some(rx) => rx.recv().await,
                        None => std::future::pending().await,
                    }
                }, if self.meeting_event_rx.is_some() => {
                    match event {
                        Some(MeetingEvent::Started { meeting_id, .. }) => {
                            // The HUD snapshot for this transition is already
                            // set synchronously in `start_meeting` (title,
                            // diarization info, started_at), ahead of this
                            // event reaching the select loop. Nothing to do.
                            tracing::info!("Meeting event: started {}", meeting_id);
                            #[cfg(unix)]
                            {
                                let view = self.config.meeting.view.clone();
                                let show = self.config.meeting.show_view_on_start;
                                tokio::task::spawn_blocking(move || {
                                    let what = crate::meeting::view::frontend::open_on_start(&view, show);
                                    tracing::info!("Meeting view on start: {}", what);
                                });
                            }
                        }
                        Some(MeetingEvent::ChunkProcessed { chunk_id, segments }) => {
                            tracing::debug!("Meeting event: chunk {} processed with {} segments",
                                chunk_id, segments.len());
                            self.publish_meeting_chunk(chunk_id, &segments);
                        }
                        Some(MeetingEvent::SpeakerRenamed { from, to }) => {
                            self.publish_meeting_rename(&from, &to);
                        }
                        Some(MeetingEvent::SegmentUpdated { segment }) => {
                            self.publish_segment_updated(&segment);
                        }
                        Some(MeetingEvent::SegmentDeleted { segment_id }) => {
                            self.publish_segment_deleted(segment_id);
                        }
                        Some(MeetingEvent::SummaryUpdated { meeting_id }) => {
                            if let Some(ref hub) = self.meeting_event_hub {
                                hub.publish_summary_updated(&meeting_id.to_string());
                            }
                        }
                        Some(MeetingEvent::Paused) => {
                            // `pause_meeting` already published this via
                            // `update_meeting_state("paused", ...)`.
                            tracing::info!("Meeting event: paused");
                        }
                        Some(MeetingEvent::Resumed) => {
                            // `resume_meeting` already published this via
                            // `update_meeting_state("recording", ...)`.
                            tracing::info!("Meeting event: resumed");
                        }
                        Some(MeetingEvent::Stopped { meeting_id }) => {
                            // `stop_meeting` already published the "idle"
                            // transition via `update_meeting_state`.
                            tracing::info!("Meeting event: stopped {}", meeting_id);
                        }
                        Some(MeetingEvent::PairProcessed(outcome)) => {
                            self.on_pair_processed(outcome).await;
                        }
                        Some(MeetingEvent::Error(msg)) => {
                            tracing::error!("Meeting error: {}", msg);
                            if let Some(ref hub) = self.meeting_event_hub {
                                hub.publish_error(&msg);
                            }
                            self.notify_meeting_error(&msg).await;
                        }
                        None => {
                            // Channel closed
                            tracing::debug!("Meeting event channel closed");
                            self.meeting_event_rx = None;
                        }
                    }
                }

                // The recording announcement's progress
                update = async {
                    match self.meeting_announce_rx.as_mut() {
                        Some(rx) => rx.recv().await,
                        None => std::future::pending().await,
                    }
                }, if self.meeting_announce_rx.is_some() => {
                    match update {
                        Some(update) => self.on_announcement_update(update).await,
                        None => self.meeting_announce_rx = None,
                    }
                }

                // Local API: lend the engine, or say why not
                Some(request) = async {
                    match &mut api_rx {
                        Some(rx) => rx.recv().await,
                        None => std::future::pending().await,
                    }
                } => {
                    match request {
                        crate::stt_api::DaemonRequest::Lease(reply) => {
                            let _ = reply.send(self.api_lease(&state));
                        }
                        crate::stt_api::DaemonRequest::EnginePanicked => {
                            self.discard_engine_after_api_panic();
                        }
                    }
                }

                // Handle graceful shutdown (SIGINT from Ctrl+C)
                _ = tokio::signal::ctrl_c() => {
                    tracing::info!("Received SIGINT, shutting down...");
                    break;
                }

                // Handle graceful shutdown (SIGTERM from systemctl stop)
                _ = sigterm.recv() => {
                    tracing::info!("Received SIGTERM, shutting down...");
                    break;
                }
            }
        }

        // Stop any active dictation capture before shutting down and always
        // restore media that this daemon suppressed for the session.
        if let Some(handle) = streaming_handle.take() {
            // Abort rather than await: a backend stuck on a dead socket
            // would otherwise hold shutdown until the service manager kills it.
            let _ = handle.cancel.send(());
            handle.task.abort();
        }
        self.cut_streaming_audio();
        if let Some(mut capture) = audio_capture.take() {
            let _ = capture.stop().await;
        }
        self.teardown_warm_capture("daemon shutting down").await;
        self.restore_recording_media();
        // Await the media duck restore fade so a SIGTERM mid-recording does
        // not exit before volumes are written back (#1125).
        if let Some(task) = self.media_fade_task.take() {
            let _ = tokio::time::timeout(Duration::from_secs(2), task).await;
        }
        notification::close_persistent().await;

        // Cleanup hotkey listener
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(mut listener) = hotkey_listener {
            let _ = listener.stop(); // Best effort cleanup
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let _ = hotkey_listener; // Silence unused variable warning

        // Abort any pending transcription task
        if let Some(task) = self.transcription_task.take() {
            task.abort();
        }
        self.active_transcriber = None;

        // Abort any pending eager chunk tasks
        for (_, task) in self.eager_chunk_tasks.drain(..) {
            task.abort();
        }

        // Stop any active meeting
        if self.meeting_daemon.is_some() {
            tracing::info!("Stopping active meeting on shutdown");
            let _ = self.stop_meeting().await;
        }

        // A clean exit, whatever GPU work is still on another thread.
        crate::gpu_quarantine::clean_exit();

        // Remove override files on shutdown
        cleanup_profile_override();

        // Remove state file on shutdown
        if let Some(ref path) = self.state_file_path {
            cleanup_state_file(path);
        }

        // Remove meeting state file on shutdown
        if let Some(ref path) = self.meeting_state_file_path {
            cleanup_state_file(path);
        }

        crate::setup::accel::clear();

        // Remove PID file on shutdown
        if let Some(ref path) = self.pid_file_path {
            cleanup_pid_file(path);
        }

        // Remove the OSD audio level socket so a stale path doesn't
        // confuse the next daemon start.
        if let Some(ref hub) = self.level_hub {
            hub.cleanup();
        }

        // Same for the meeting event socket.
        if let Some(ref hub) = self.meeting_event_hub {
            hub.cleanup();
        }

        #[cfg(target_os = "linux")]
        if let Some(tray) = self.tray.take() {
            tray.shutdown().await;
        }

        tracing::info!("Daemon stopped");

        // Exit without unwinding. Everything this daemon owns is already
        // released above: profile override, state file, meeting state file,
        // PID file and the OSD level socket. What remains between here and
        // `main` returning is tokio teardown plus `_dl_fini` running the
        // static destructors of ONNX Runtime, ROCm/MIGraphX and PipeWire, and
        // that stretch is actively hostile:
        //
        //   * The ORT/MIGraphX stack releases a shared_ptr it has already
        //     freed, decrementing a refcount inside a chunk parked in glibc's
        //     448-byte bin. Nothing faults at the time. glibc aborts on the
        //     next free landing in that size class, which at exit is
        //     PipeWire's `pw_log_topic_unregister`. PipeWire is the detector,
        //     not the cause; any 448-class free would do it. Each abort costs
        //     a ~1.9 GB core dump, a desktop crash notification, and a unit
        //     recorded as `Failed with result 'core-dump'`.
        //   * ROCm's AsyncEventsLoop threads park indefinitely in KFD ioctls
        //     and MIGraphX's embedded LLVM thread pool never joins, so the
        //     same teardown can hang instead of aborting.
        //
        // ANY CLEANUP THIS DAEMON NEEDS MUST GO ABOVE THIS LINE. Code added
        // below it will never run.
        //
        // `_exit` skips stdio flushing. Rust's stderr is unbuffered so the
        // tracing output above is already out; anything that starts buffering
        // daemon output has to flush before reaching here.
        unsafe { libc::_exit(0) };
    }
}

/// Stops a background task when the daemon's run ends.
struct AbortOnDrop(Option<tokio::task::JoinHandle<()>>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        if let Some(task) = self.0.take() {
            task.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn profile_post_process_uses_the_main_trim_and_edit_list() {
        let base = crate::config::PostProcessConfig {
            command: "main".into(),
            trim: false,
            edit_list: true,
            ..Default::default()
        };
        let cfg = profile_post_process_config(Some(&base), "profile-cmd", 1234);
        assert_eq!(cfg.command, "profile-cmd");
        assert_eq!(cfg.timeout_ms, 1234);
        assert!(
            !cfg.trim,
            "trim = false in [output.post_process] applies to profiles"
        );
        assert!(cfg.edit_list);
        let cfg = profile_post_process_config(None, "profile-cmd", 1234);
        assert!(cfg.trim, "no main section: the default (trim) stays");
        assert!(!cfg.edit_list);
    }

    mod history_contracts {
        include!("daemon/history_contract_tests.rs");
    }

    #[test]
    fn tray_language_is_deferred_and_rebuilds_cached_runtime_only_at_idle() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[whisper]\nmodel = \"base\"\nlanguage = \"en\"\n").unwrap();
        let config = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let mut daemon = super::Daemon::new(config, Some(path));
        daemon.queue_language("fr").unwrap();
        assert_eq!(daemon.config.active_language(), Some("en"));
        assert!(!daemon.apply_pending_language(false));
        assert_eq!(daemon.config.active_language(), Some("en"));
        assert!(daemon.apply_pending_language(true));
        assert_eq!(daemon.config.active_language(), Some("fr"));
        assert!(daemon.transcriber_preloaded.is_none());
        assert!(daemon.override_cache.is_none());
        assert!(daemon.model_manager.is_some());
        assert!(!daemon.apply_pending_language(true));
    }

    /// The local API borrows the engine only while the daemon is idle, and
    /// never loads a model on the event loop.
    #[test]
    fn api_lease_follows_the_daemon_state() {
        use crate::stt_api::{BusyReason, Lease};
        struct Resident;
        impl Transcriber for Resident {
            fn transcribe(
                &self,
                _: &[f32],
            ) -> std::result::Result<String, crate::error::TranscribeError> {
                Ok(String::new())
            }
        }

        let mut config = crate::config::Config::default();
        config.engine = crate::config::TranscriptionEngine::Parakeet;
        let mut daemon = super::Daemon::new(config, None);
        let resident: Arc<dyn Transcriber> = Arc::new(Resident);
        daemon.transcriber_preloaded = Some(resident.clone());

        match daemon.api_lease(&State::Idle) {
            Lease::Ready(engine) => assert!(Arc::ptr_eq(&engine, &resident)),
            _ => panic!("an idle daemon lends its resident engine"),
        }
        let recording = State::Recording {
            started_at: Instant::now(),
            model_override: None,
        };
        assert!(matches!(
            daemon.api_lease(&recording),
            Lease::Busy(BusyReason::Dictation)
        ));
        assert!(matches!(
            daemon.api_lease(&State::Transcribing { audio: Vec::new() }),
            Lease::Busy(BusyReason::Dictation)
        ));

        // After a panic discards the engine, the API loads its own.
        daemon.discard_engine_after_api_panic();
        assert!(daemon.transcriber_preloaded.is_none());
        assert!(matches!(daemon.api_lease(&State::Idle), Lease::Load(_)));
    }

    #[test]
    fn api_lease_never_loads_whisper_on_the_event_loop() {
        use crate::stt_api::Lease;
        let mut config = crate::config::Config::default();
        config.whisper.model = "/nonexistent/voxtype-api-test.bin".into();
        config.whisper.on_demand_loading = false;
        let mut daemon = super::Daemon::new(config.clone(), None);
        daemon.model_manager = Some(ModelManager::new(&config.whisper, None));
        // Nothing is loaded, so the API is told to load its own rather than
        // the loop loading (or failing to load) the model itself.
        assert!(matches!(daemon.api_lease(&State::Idle), Lease::Load(_)));

        config.whisper.on_demand_loading = true;
        let mut daemon = super::Daemon::new(config, None);
        assert!(matches!(daemon.api_lease(&State::Idle), Lease::Load(_)));
    }

    /// The startup preload failing used to end the daemon, and systemd
    /// restarted it into the same failure, so the tray, status, meetings and
    /// history went with it. It keeps running now, marked as failed so the
    /// tray does not claim to be ready.
    #[tokio::test]
    async fn a_model_that_fails_to_preload_leaves_the_daemon_running() {
        // The failure writes the model_unavailable marker into the runtime
        // directory, so run in a child with a scratch one: the real one
        // belongs to the user's daemon, whose status would turn to "model
        // failed to load".
        let scratch = tempfile::tempdir().unwrap();
        let runtime = scratch.path().join("runtime");
        if !crate::test_support::own_process(
            "daemon::tests::a_model_that_fails_to_preload_leaves_the_daemon_running",
            |command| {
                command.env("XDG_RUNTIME_DIR", &runtime);
            },
        ) {
            assert!(
                runtime
                    .join("voxtype")
                    .join(crate::status_json::MODEL_UNAVAILABLE_FILE)
                    .exists(),
                "the marker lands in the scratch runtime directory"
            );
            return;
        }
        std::fs::create_dir_all(Config::runtime_dir()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut config = crate::config::Config::default();
        config.whisper.model = dir.path().join("missing.bin").to_string_lossy().into();
        config.whisper.on_demand_loading = false;
        config.audio.feedback.enabled = false;
        let mut daemon = super::Daemon::new(config.clone(), None);
        let mut manager = ModelManager::new(&config.whisper, None);
        // A variant mismatch already explained the failure, so no desktop
        // notice is posted from a unit test.
        daemon.preload_at_startup(&mut manager, true).await;
        assert!(daemon.model_failed_at_startup);
        assert!(daemon.transcriber_preloaded.is_none());
    }

    #[tokio::test]
    async fn a_model_that_preloads_is_not_flagged() {
        let mut config = crate::config::Config::default();
        // On-demand loading makes preload a no-op that succeeds.
        config.whisper.on_demand_loading = true;
        let mut daemon = super::Daemon::new(config.clone(), None);
        let mut manager = ModelManager::new(&config.whisper, None);
        daemon.preload_at_startup(&mut manager, true).await;
        assert!(!daemon.model_failed_at_startup);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_tray_does_not_say_ready_while_the_startup_model_is_broken() {
        use crate::tray::TrayState;
        assert_eq!(super::tray_state_for("idle", false), TrayState::Idle);
        assert_eq!(super::tray_state_for("idle", true), TrayState::Error);
        // Busy states are still shown as they are.
        assert_eq!(
            super::tray_state_for("recording", true),
            TrayState::Recording
        );
        assert_eq!(
            super::tray_state_for("transcribing", true),
            TrayState::Transcribing
        );
    }

    use super::*;
    use crate::config::{TranscriptionEngine, WhisperMode};
    use crate::transcribe::StreamingTranscriber;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn test_tail_quiet_threshold() {
        // Too short to measure a floor: the cap
        assert_eq!(tail_quiet_threshold(&[0.01; 10]), 0.05);
        // Three times the 10th-percentile frame, ignoring digital silence
        let mut frames = vec![0.0; 50];
        frames.extend([0.004; 20]);
        frames.extend([0.2; 80]);
        assert!((tail_quiet_threshold(&frames) - 0.012).abs() < 1e-6);
        // A noisy room still leaves the bar under quiet speech
        assert_eq!(tail_quiet_threshold(&[0.03; 100]), 0.05);
        // A gated mic that sends near-zeros gets the floor
        assert_eq!(tail_quiet_threshold(&[0.0002; 100]), 0.001);
    }

    /// Fallback output that records what it was handed.
    struct RecordingOutput {
        got: Arc<std::sync::Mutex<Option<String>>>,
        succeed: bool,
    }

    #[async_trait::async_trait]
    impl TextOutput for RecordingOutput {
        async fn output(&self, text: &str) -> std::result::Result<(), crate::error::OutputError> {
            *self.got.lock().unwrap() = Some(text.to_string());
            if self.succeed {
                Ok(())
            } else {
                Err(crate::error::OutputError::AllMethodsFailed)
            }
        }
        async fn is_available(&self) -> bool {
            true
        }
        fn name(&self) -> &'static str {
            "recording"
        }
    }

    /// A take of only filler words does not run the post-process command.
    #[tokio::test]
    async fn a_take_of_only_filler_words_skips_post_processing() {
        let scratch = TempDir::new().unwrap();
        if !crate::test_support::own_process(
            "daemon::tests::a_take_of_only_filler_words_skips_post_processing",
            |child| {
                child
                    .env("HOME", scratch.path())
                    .env("XDG_RUNTIME_DIR", scratch.path().join("runtime"))
                    .env("XDG_STATE_HOME", scratch.path().join("state"))
                    .env("XDG_CONFIG_HOME", scratch.path().join("config"))
                    .env_remove("DBUS_SESSION_BUS_ADDRESS")
                    .env_remove("WAYLAND_DISPLAY")
                    .env_remove("DISPLAY");
            },
        ) {
            return;
        }

        let dir = TempDir::new().unwrap();
        let ran = dir.path().join("post-process-ran");
        let target = dir.path().join("dictation.txt");
        let mut config = Config::default();
        config.audio.feedback.enabled = false;
        config.text.filter_filler_words = true;
        config.output.mode = OutputMode::File;
        config.output.file_path = Some(target.clone());
        config.output.fallback_to_clipboard = false;
        config.output.post_process = Some(crate::config::PostProcessConfig {
            command: format!("touch '{}'; cat", ran.display()),
            timeout_ms: 5000,
            ..Default::default()
        });

        let mut daemon = Daemon::new(config, None);
        let mut state = State::Transcribing { audio: Vec::new() };
        daemon
            .handle_transcription_result(&mut state, Ok(Ok("um uh".to_string())))
            .await;

        assert!(state.is_idle());
        assert!(
            !ran.exists(),
            "the post-process command ran for a take of only fillers"
        );
        assert!(
            fs::read_to_string(&target)
                .unwrap_or_default()
                .trim()
                .is_empty(),
            "nothing was output"
        );
        let sidecar = fs::read_to_string(result_sidecar_path(&target))
            .expect("a waiting record stop --wait client is told the take was empty");
        assert!(sidecar.contains(r#""status":"empty""#), "{sidecar}");
    }

    /// A take of a spoken "new line" is a line break the user asked for, not
    /// an empty take: it still reaches post-processing and the output.
    #[tokio::test]
    async fn a_take_of_a_spoken_line_break_is_still_delivered() {
        let scratch = TempDir::new().unwrap();
        if !crate::test_support::own_process(
            "daemon::tests::a_take_of_a_spoken_line_break_is_still_delivered",
            |child| {
                child
                    .env("HOME", scratch.path())
                    .env("XDG_RUNTIME_DIR", scratch.path().join("runtime"))
                    .env("XDG_STATE_HOME", scratch.path().join("state"))
                    .env("XDG_CONFIG_HOME", scratch.path().join("config"))
                    .env_remove("DBUS_SESSION_BUS_ADDRESS")
                    .env_remove("WAYLAND_DISPLAY")
                    .env_remove("DISPLAY");
            },
        ) {
            return;
        }

        let dir = TempDir::new().unwrap();
        let ran = dir.path().join("post-process-ran");
        let target = dir.path().join("dictation.txt");
        let mut config = Config::default();
        config.audio.feedback.enabled = false;
        config.text.filter_filler_words = true;
        config.text.spoken_punctuation = true;
        config.output.mode = OutputMode::File;
        config.output.file_path = Some(target.clone());
        config.output.fallback_to_clipboard = false;
        config.output.post_process = Some(crate::config::PostProcessConfig {
            command: format!("touch '{}'; cat", ran.display()),
            timeout_ms: 5000,
            ..Default::default()
        });

        let mut daemon = Daemon::new(config, None);
        let mut state = State::Transcribing { audio: Vec::new() };
        daemon
            .handle_transcription_result(&mut state, Ok(Ok("new line".to_string())))
            .await;

        assert!(state.is_idle());
        assert!(
            ran.exists(),
            "a spoken line break was dropped as an empty take"
        );
    }

    /// The dictation path end to end (text cleanup, post-processing, file
    /// output), with what it logs captured as the daemon's formatter writes
    /// it. At info, the level the daemon and its systemd unit run at, the
    /// log says a dictation happened and how long it was, and carries none
    /// of its words at any stage. At debug the words are there, which is
    /// how a recognition problem gets reported.
    ///
    /// Runs in a process of its own so the daemon's runtime directory
    /// (state file, per-recording override files) is a scratch one, not
    /// the session's, and so the log capture is the only subscriber.
    #[tokio::test]
    async fn dictated_text_stays_out_of_the_log_at_the_default_level() {
        let scratch = TempDir::new().unwrap();
        if !crate::test_support::own_process(
            "daemon::tests::dictated_text_stays_out_of_the_log_at_the_default_level",
            |child| {
                child
                    .env("HOME", scratch.path())
                    .env("XDG_RUNTIME_DIR", scratch.path().join("runtime"))
                    .env("XDG_STATE_HOME", scratch.path().join("state"))
                    .env("XDG_CONFIG_HOME", scratch.path().join("config"))
                    .env_remove("DBUS_SESSION_BUS_ADDRESS")
                    .env_remove("WAYLAND_DISPLAY")
                    .env_remove("DISPLAY");
            },
        ) {
            return;
        }

        let spoken = "meet me at the quarry at nine";
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("dictation.txt");
        let mut config = Config::default();
        config.audio.feedback.enabled = false;
        config
            .text
            .replacements
            .insert("quarry".to_string(), "harbour".to_string());
        config.output.mode = OutputMode::File;
        config.output.file_path = Some(target.clone());
        config.output.fallback_to_clipboard = false;
        config.output.post_process = Some(crate::config::PostProcessConfig {
            command: "tr '[:lower:]' '[:upper:]'".to_string(),
            timeout_ms: 5000,
            trim: true,
            fallback_on_empty: true,
            edit_list: false,
            ..Default::default()
        });

        for level in [tracing::Level::INFO, tracing::Level::DEBUG] {
            let _ = fs::remove_file(&target);
            let capture = crate::test_support::LogCapture::at(level);
            let mut daemon = Daemon::new(config.clone(), None);
            let mut state = State::Transcribing { audio: Vec::new() };
            daemon
                .handle_transcription_result(&mut state, Ok(Ok(spoken.to_string())))
                .await;
            let logged = capture.text();
            drop(capture);

            assert!(state.is_idle());
            assert_eq!(
                fs::read_to_string(&target).unwrap(),
                "MEET ME AT THE HARBOUR AT NINE\n",
                "the dictation went through cleanup and post-processing"
            );
            assert!(
                logged.contains("Transcribed 29 chars (whisper engine)"),
                "{logged}"
            );
            assert!(logged.contains("Post-processed: changed: true"), "{logged}");

            // The words as recognized, after cleanup and after
            // post-processing.
            let stages = ["at the quarry", "at the harbour", "AT THE HARBOUR"];
            if level == tracing::Level::INFO {
                let lowered = logged.to_lowercase();
                for words in ["meet me", "quarry", "harbour", "at nine"] {
                    assert!(
                        !lowered.contains(words),
                        "dictated text in the log at info: {logged}"
                    );
                }
            } else {
                for words in stages {
                    assert!(logged.contains(words), "{words:?} not at debug: {logged}");
                }
            }
        }
    }

    /// Run the calling test (`test_path`, its full path) in a process of its
    /// own, with scratch home, runtime, state, config and data directories and
    /// no display or session bus, so per-recording override files and
    /// anything the daemon writes stay out of the session's. Returns true in
    /// the child, where the test goes on.
    fn own_scratch_process(test_path: &str) -> bool {
        let scratch = TempDir::new().unwrap();
        crate::test_support::own_process(test_path, |child| {
            child
                .env("HOME", scratch.path())
                .env("XDG_RUNTIME_DIR", scratch.path().join("runtime"))
                .env("XDG_STATE_HOME", scratch.path().join("state"))
                .env("XDG_CONFIG_HOME", scratch.path().join("config"))
                .env("XDG_DATA_HOME", scratch.path().join("data"))
                .env_remove("DBUS_SESSION_BUS_ADDRESS")
                .env_remove("WAYLAND_DISPLAY")
                .env_remove("DISPLAY");
        })
    }

    /// What `voxtype record start|stop --profile <name>` does before it
    /// signals the daemon.
    fn cli_names_profile(name: &str) {
        let dir = Config::runtime_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("profile_override"), name).unwrap();
    }

    /// Streaming needs the model loaded at startup. With on-demand loading
    /// the daemon records every dictation in batch, and says so at startup.
    #[tokio::test]
    async fn streaming_with_on_demand_loading_is_reported_at_startup() {
        if !own_scratch_process(
            "daemon::tests::streaming_with_on_demand_loading_is_reported_at_startup",
        ) {
            return;
        }
        for (on_demand, warned) in [(true, true), (false, false)] {
            let log = crate::test_support::LogCapture::at(tracing::Level::WARN);
            let mut config = Config {
                state_file: None,
                ..Default::default()
            };
            config.whisper.streaming = true;
            config.whisper.on_demand_loading = on_demand;
            drop(Daemon::new(config, None));
            assert_eq!(
                log.text()
                    .contains("on_demand_loading = true loads the model"),
                warned,
                "on_demand_loading = {on_demand}: {}",
                log.text()
            );
        }
    }

    /// A recording's `--profile` reaches every stage of the dictation, not
    /// only the first one that reads its override file (#1097), and so does
    /// its vocabulary: the top-level `[vocabulary]`, then the profile's, for
    /// the engine and the text correction. Each test runs in a process of its
    /// own, since the profile travels through the runtime directory, which
    /// must be a scratch one.
    mod recording_profile {
        use super::*;
        use crate::config::{PostProcessConfig, Profile, VocabularyConfig};

        fn in_scratch_runtime(test: &str) -> bool {
            own_scratch_process(&format!("daemon::tests::recording_profile::{test}"))
        }

        /// Default post-processing tags text DEFAULT:, the `notes` profile
        /// tags it NOTES:, and `calendar` adds a vocabulary to its command.
        fn config(target: &Path) -> Config {
            let mut config = Config::default();
            config.audio.feedback.enabled = false;
            config.whisper.on_demand_loading = false;
            config.output.mode = OutputMode::File;
            config.output.file_path = Some(target.to_path_buf());
            config.output.fallback_to_clipboard = false;
            config.output.post_process = Some(PostProcessConfig {
                command: "sed 's/^/DEFAULT:/'".to_string(),
                timeout_ms: 5000,
                trim: true,
                fallback_on_empty: true,
                edit_list: false,
                ..Default::default()
            });
            config.profiles.insert(
                "notes".to_string(),
                Profile {
                    post_process_command: Some("sed 's/^/NOTES:/'".to_string()),
                    post_process_timeout_ms: Some(5000),
                    ..Profile::default()
                },
            );
            config.profiles.insert(
                "calendar".to_string(),
                Profile {
                    vocabulary: VocabularyConfig {
                        terms: vec!["PipeWire".to_string()],
                        terms_file: None,
                    },
                    post_process_command: Some("sed 's/^/CALENDAR:/'".to_string()),
                    post_process_timeout_ms: Some(5000),
                    ..Profile::default()
                },
            );
            config
        }

        /// `config(target)` with more top-level tables, written as a user
        /// writes them in config.toml. `config(target)` serializes an empty
        /// `[vocabulary]` table; it is removed, so `tables` alone decides
        /// whether the config has one. A table in `tables` replaces the
        /// base's table of that name whole; it is not merged.
        fn config_with(target: &Path, tables: &str) -> Config {
            let mut document = toml::Table::try_from(config(target)).unwrap();
            document.remove("vocabulary");
            document.extend(tables.parse::<toml::Table>().unwrap());
            document.try_into().unwrap()
        }

        /// Transcriber prep, which reads the recording's vocabulary again
        /// once the recording stops.
        fn prepare_transcriber(daemon: &mut Daemon) -> Vec<String> {
            daemon.recording_vocabulary_terms()
        }

        async fn deliver(daemon: &mut Daemon, spoken: &str) {
            let mut state = State::Transcribing { audio: Vec::new() };
            daemon
                .handle_transcription_result(&mut state, Ok(Ok(spoken.to_string())))
                .await;
            assert!(state.is_idle());
        }

        fn streaming_state(file_output_path: Option<PathBuf>) -> State {
            State::Streaming {
                started_at: std::time::Instant::now(),
                model_override: None,
                partial_buffer: String::new(),
                finalized_text: String::new(),
                typed_chars: 0,
                file_output_path,
            }
        }

        #[tokio::test]
        async fn batch_post_processing_runs_the_profile_command() {
            if !in_scratch_runtime("batch_post_processing_runs_the_profile_command") {
                return;
            }
            let dir = TempDir::new().unwrap();
            let target = dir.path().join("dictation.txt");
            let mut daemon = Daemon::new(config(&target), None);

            cli_names_profile("notes");
            daemon.prepare_for_recording(None);
            prepare_transcriber(&mut daemon);
            deliver(&mut daemon, "hello there").await;

            assert_eq!(fs::read_to_string(&target).unwrap(), "NOTES:hello there\n");
        }

        #[tokio::test]
        async fn profile_vocabulary_and_command_both_apply() {
            if !in_scratch_runtime("profile_vocabulary_and_command_both_apply") {
                return;
            }
            let dir = TempDir::new().unwrap();
            let target = dir.path().join("dictation.txt");
            let mut daemon = Daemon::new(config(&target), None);

            cli_names_profile("calendar");
            daemon.prepare_for_recording(None);
            assert_eq!(prepare_transcriber(&mut daemon), vec!["PipeWire"]);
            deliver(&mut daemon, "pipe wire works").await;

            assert_eq!(
                fs::read_to_string(&target).unwrap(),
                "CALENDAR:PipeWire works\n"
            );
        }

        /// #1194: editing a profile's `terms_file` takes effect on the next
        /// recording without restarting the daemon, while invalid JSON keeps
        /// the previous terms and a missing file disables file terms until it
        /// returns. Only the active profile is checked.
        #[tokio::test]
        async fn profile_terms_file_reloads_on_change_at_recording_start() {
            if !in_scratch_runtime("profile_terms_file_reloads_on_change_at_recording_start") {
                return;
            }
            let dir = TempDir::new().unwrap();
            let target = dir.path().join("dictation.txt");
            let terms_path = dir.path().join("code-terms.json");
            let other_terms_path = dir.path().join("other-terms.json");
            fs::write(&terms_path, r#"["PipeWire"]"#).unwrap();
            fs::write(&other_terms_path, r#"["Waybar"]"#).unwrap();

            let set_mtime = |path: &Path, secs: u64| {
                let ts =
                    std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000 + secs);
                fs::OpenOptions::new()
                    .write(true)
                    .open(path)
                    .unwrap()
                    .set_modified(ts)
                    .unwrap();
            };
            set_mtime(&terms_path, 10);
            set_mtime(&other_terms_path, 10);

            let mut cfg = config(&target);
            cfg.output.post_process = None;
            cfg.profiles.insert(
                "code".to_string(),
                Profile {
                    vocabulary: VocabularyConfig {
                        terms: vec!["Voxtype".to_string()],
                        terms_file: Some(terms_path.clone()),
                    },
                    ..Profile::default()
                },
            );
            cfg.profiles.insert(
                "other".to_string(),
                Profile {
                    vocabulary: VocabularyConfig {
                        terms: Vec::new(),
                        terms_file: Some(other_terms_path.clone()),
                    },
                    ..Profile::default()
                },
            );

            let mut daemon = Daemon::new(cfg, None);

            // Take 1: initial file terms apply to biasing and post-hoc cleanup.
            cli_names_profile("code");
            daemon.prepare_for_recording(None);
            assert_eq!(
                prepare_transcriber(&mut daemon),
                vec!["Voxtype", "PipeWire"]
            );
            deliver(&mut daemon, "Vox tipe uses pipe wire").await;
            assert_eq!(
                fs::read_to_string(&target).unwrap(),
                "Voxtype uses PipeWire\n"
            );

            // Edit both files; take 2 runs `code` so only `code` reloads.
            fs::write(&terms_path, r#"["Hyprland"]"#).unwrap();
            set_mtime(&terms_path, 20);
            fs::write(&other_terms_path, r#"["Tailscale"]"#).unwrap();
            set_mtime(&other_terms_path, 20);

            cli_names_profile("code");
            daemon.prepare_for_recording(None);
            assert_eq!(
                prepare_transcriber(&mut daemon),
                vec!["Voxtype", "Hyprland"]
            );
            let other_terms: Vec<String> = daemon
                .vocabularies
                .for_profile(Some("other"))
                .map(|v| v.terms().map(str::to_string).collect())
                .unwrap_or_default();
            assert_eq!(
                other_terms,
                vec!["Waybar"],
                "unrelated profile terms_file must not be stat'd or reloaded"
            );
            deliver(&mut daemon, "Vox tipe runs hyper land").await;
            assert_eq!(
                fs::read_to_string(&target).unwrap(),
                "Voxtype runs Hyprland\n"
            );

            // Invalid JSON keeps the previous terms.
            fs::write(&terms_path, "{broken json").unwrap();
            set_mtime(&terms_path, 30);
            cli_names_profile("code");
            daemon.prepare_for_recording(None);
            assert_eq!(
                prepare_transcriber(&mut daemon),
                vec!["Voxtype", "Hyprland"]
            );
            deliver(&mut daemon, "hyper land stays").await;
            assert_eq!(fs::read_to_string(&target).unwrap(), "Hyprland stays\n");

            // Missing file disables file terms while keeping inline terms.
            fs::remove_file(&terms_path).unwrap();
            cli_names_profile("code");
            daemon.prepare_for_recording(None);
            assert_eq!(prepare_transcriber(&mut daemon), vec!["Voxtype"]);
            deliver(&mut daemon, "Vox tipe and hyper land").await;
            assert_eq!(
                fs::read_to_string(&target).unwrap(),
                "Voxtype and hyper land\n"
            );

            // File returns with new terms.
            fs::write(&terms_path, r#"["Tailscale"]"#).unwrap();
            set_mtime(&terms_path, 40);
            cli_names_profile("code");
            daemon.prepare_for_recording(None);
            assert_eq!(
                prepare_transcriber(&mut daemon),
                vec!["Voxtype", "Tailscale"]
            );
            deliver(&mut daemon, "Vox tipe over tail scale").await;
            assert_eq!(
                fs::read_to_string(&target).unwrap(),
                "Voxtype over Tailscale\n"
            );
        }

        #[tokio::test]
        async fn profile_output_mode_reaches_output() {
            if !in_scratch_runtime("profile_output_mode_reaches_output") {
                return;
            }
            let dir = TempDir::new().unwrap();
            let target = dir.path().join("dictation.txt");
            let mut config = config(&target);
            config.output.mode = OutputMode::Clipboard;
            config.profiles.insert(
                "to-file".to_string(),
                Profile {
                    output_mode: Some(OutputMode::File),
                    ..Profile::default()
                },
            );
            let mut daemon = Daemon::new(config, None);
            let typed = Arc::new(std::sync::Mutex::new(None));
            daemon.history_test_output_chain = Some(vec![Box::new(RecordingOutput {
                got: typed.clone(),
                succeed: true,
            })]);

            cli_names_profile("to-file");
            daemon.prepare_for_recording(None);
            prepare_transcriber(&mut daemon);
            deliver(&mut daemon, "hello there").await;

            assert_eq!(
                fs::read_to_string(&target).unwrap(),
                "DEFAULT:hello there\n"
            );
            assert_eq!(*typed.lock().unwrap(), None, "the default output ran");
        }

        #[tokio::test]
        async fn profile_named_only_at_stop_still_applies() {
            if !in_scratch_runtime("profile_named_only_at_stop_still_applies") {
                return;
            }
            let dir = TempDir::new().unwrap();
            let target = dir.path().join("dictation.txt");
            let mut daemon = Daemon::new(config(&target), None);

            daemon.prepare_for_recording(None);
            cli_names_profile("notes");
            prepare_transcriber(&mut daemon);
            deliver(&mut daemon, "hello there").await;

            assert_eq!(fs::read_to_string(&target).unwrap(), "NOTES:hello there\n");
        }

        #[tokio::test]
        async fn streamed_segments_keep_the_profile() {
            if !in_scratch_runtime("streamed_segments_keep_the_profile") {
                return;
            }
            let dir = TempDir::new().unwrap();
            let mut daemon = Daemon::new(config(&dir.path().join("unused.txt")), None);
            let typed = Arc::new(std::sync::Mutex::new(None));
            let chain: Vec<Box<dyn TextOutput>> = vec![Box::new(RecordingOutput {
                got: typed.clone(),
                succeed: true,
            })];

            cli_names_profile("calendar");
            daemon.prepare_for_recording(None);
            let mut state = streaming_state(None);
            let mut session = StreamingSession::new(0);
            // The event pump looks the vocabulary up for each final segment.
            for segment in ["pipe wire starts", "pipe wire stops"] {
                let profile = daemon.recording_profile();
                let vocabulary = daemon.vocabularies.for_profile(profile.as_deref());
                session
                    .commit_segment(
                        &chain,
                        segment,
                        Some((&daemon.text_processor, vocabulary)),
                        None,
                        None,
                    )
                    .await
                    .unwrap();
                let delivered = typed.lock().unwrap().clone().unwrap();
                assert!(
                    delivered.contains("PipeWire"),
                    "{segment:?} -> {delivered:?}"
                );
            }

            daemon
                .end_streaming(
                    &mut state,
                    &mut None,
                    &mut None,
                    &mut Some(session),
                    &mut Some(chain),
                    StreamingEndReason::Completed,
                )
                .await;
            assert!(state.is_idle());
            assert_eq!(daemon.recording_profile(), None, "outlived its dictation");
        }

        #[tokio::test]
        async fn streamed_file_output_keeps_the_profile_through_end_streaming() {
            if !in_scratch_runtime("streamed_file_output_keeps_the_profile_through_end_streaming") {
                return;
            }
            let dir = TempDir::new().unwrap();
            let target = dir.path().join("dictation.txt");
            let mut daemon = Daemon::new(config(&target), None);

            cli_names_profile("calendar");
            daemon.prepare_for_recording(None);
            let mut state = streaming_state(Some(target.clone()));
            let mut session = StreamingSession::new(0);
            session.commit_segment_silent("pipe wire works");
            daemon
                .end_streaming(
                    &mut state,
                    &mut None,
                    &mut None,
                    &mut Some(session),
                    &mut None,
                    StreamingEndReason::Completed,
                )
                .await;

            assert!(state.is_idle());
            assert_eq!(fs::read_to_string(&target).unwrap(), "PipeWire works\n");
            assert_eq!(daemon.recording_profile(), None, "outlived its dictation");
        }

        #[tokio::test]
        async fn global_vocabulary_applies_without_a_profile() {
            if !in_scratch_runtime("global_vocabulary_applies_without_a_profile") {
                return;
            }
            let dir = TempDir::new().unwrap();
            let target = dir.path().join("dictation.txt");
            let config = config_with(&target, "[vocabulary]\nterms = [\"Voxtype\"]");
            let mut daemon = Daemon::new(config, None);

            daemon.prepare_for_recording(None);
            assert_eq!(prepare_transcriber(&mut daemon), vec!["Voxtype"]);
            deliver(&mut daemon, "vox type works").await;

            assert_eq!(
                fs::read_to_string(&target).unwrap(),
                "DEFAULT:Voxtype works\n"
            );
        }

        #[tokio::test]
        async fn global_terms_come_first_and_profile_repeats_drop() {
            if !in_scratch_runtime("global_terms_come_first_and_profile_repeats_drop") {
                return;
            }
            let dir = TempDir::new().unwrap();
            let target = dir.path().join("dictation.txt");
            let mut config =
                config_with(&target, "[vocabulary]\nterms = [\"Voxtype\", \"PipeWire\"]");
            config
                .profiles
                .get_mut("calendar")
                .unwrap()
                .vocabulary
                .terms = vec!["Tailscale".to_string(), "pipewire".to_string()];
            let mut daemon = Daemon::new(config, None);

            cli_names_profile("calendar");
            daemon.prepare_for_recording(None);
            assert_eq!(
                prepare_transcriber(&mut daemon),
                vec!["Voxtype", "PipeWire", "Tailscale"]
            );
            deliver(&mut daemon, "vox type and pipe wire over tail scale").await;

            assert_eq!(
                fs::read_to_string(&target).unwrap(),
                "CALENDAR:Voxtype and PipeWire over Tailscale\n"
            );
        }

        #[tokio::test]
        async fn absent_or_empty_global_vocabulary_changes_nothing() {
            if !in_scratch_runtime("absent_or_empty_global_vocabulary_changes_nothing") {
                return;
            }
            let dir = TempDir::new().unwrap();
            for (name, tables) in [("absent", ""), ("empty", "[vocabulary]\nterms = []")] {
                let target = dir.path().join(format!("{name}.txt"));
                let mut daemon = Daemon::new(config_with(&target, tables), None);

                daemon.prepare_for_recording(None);
                assert!(prepare_transcriber(&mut daemon).is_empty(), "{name}");
                deliver(&mut daemon, "vox type works").await;

                assert_eq!(
                    fs::read_to_string(&target).unwrap(),
                    "DEFAULT:vox type works\n",
                    "{name}"
                );
            }
        }

        #[tokio::test]
        async fn streamed_file_output_gets_the_global_vocabulary() {
            if !in_scratch_runtime("streamed_file_output_gets_the_global_vocabulary") {
                return;
            }
            let dir = TempDir::new().unwrap();
            let target = dir.path().join("dictation.txt");
            let config = config_with(&target, "[vocabulary]\nterms = [\"Voxtype\"]");
            let mut daemon = Daemon::new(config, None);

            daemon.prepare_for_recording(None);
            let mut state = streaming_state(Some(target.clone()));
            let mut session = StreamingSession::new(0);
            session.commit_segment_silent("vox type works");
            daemon
                .end_streaming(
                    &mut state,
                    &mut None,
                    &mut None,
                    &mut Some(session),
                    &mut None,
                    StreamingEndReason::Completed,
                )
                .await;

            assert!(state.is_idle());
            assert_eq!(fs::read_to_string(&target).unwrap(), "Voxtype works\n");
        }

        /// The post-process command reads the recording's vocabulary, the
        /// same merged list the engine gets, one term per line.
        #[tokio::test]
        async fn post_process_command_gets_the_recording_vocabulary() {
            if !in_scratch_runtime("post_process_command_gets_the_recording_vocabulary") {
                return;
            }
            let dir = TempDir::new().unwrap();
            let target = dir.path().join("dictation.txt");
            let mut config =
                config_with(&target, "[vocabulary]\nterms = [\"Voxtype\", \"PipeWire\"]");
            let print_vocabulary = "printf '%s' \"$VOXTYPE_VOCABULARY\" | tr '\\n' ','";
            config.output.post_process.as_mut().unwrap().command = print_vocabulary.to_string();
            let calendar = config.profiles.get_mut("calendar").unwrap();
            calendar.vocabulary.terms = vec!["Tailscale".to_string()];
            calendar.post_process_command = Some(print_vocabulary.to_string());
            let mut daemon = Daemon::new(config, None);

            daemon.prepare_for_recording(None);
            prepare_transcriber(&mut daemon);
            deliver(&mut daemon, "hello there").await;
            assert_eq!(
                fs::read_to_string(&target).unwrap(),
                "Voxtype,PipeWire\n",
                "no profile: the global terms"
            );

            cli_names_profile("calendar");
            daemon.prepare_for_recording(None);
            prepare_transcriber(&mut daemon);
            deliver(&mut daemon, "hello there").await;
            assert_eq!(
                fs::read_to_string(&target).unwrap(),
                "Voxtype,PipeWire,Tailscale\n",
                "a profile: global terms, then the profile's"
            );
        }

        /// Records the vocabulary it was last given, and the one each
        /// transcription ran with.
        #[derive(Default)]
        struct VocabularyProbe {
            last_set: std::sync::Mutex<Vec<String>>,
            per_transcription: std::sync::Mutex<Vec<Vec<String>>>,
        }

        impl VocabularyProbe {
            fn terms(&self) -> Vec<String> {
                self.last_set.lock().unwrap().clone()
            }

            fn transcribed_with(&self) -> Vec<Vec<String>> {
                self.per_transcription.lock().unwrap().clone()
            }
        }

        impl Transcriber for VocabularyProbe {
            fn transcribe(
                &self,
                _samples: &[f32],
            ) -> std::result::Result<String, crate::error::TranscribeError> {
                self.per_transcription.lock().unwrap().push(self.terms());
                Ok(String::new())
            }

            fn set_vocabulary(&self, terms: &[String]) {
                *self.last_set.lock().unwrap() = terms.to_vec();
            }
        }

        /// Load `probe` as dictation's local Whisper model, as `run` does
        /// with `on_demand_loading = false`.
        fn load_whisper_model(daemon: &mut Daemon, probe: Arc<VocabularyProbe>) {
            let mut manager = crate::model_manager::ModelManager::new(&daemon.config.whisper, None);
            let model = daemon.config.whisper.model.clone();
            manager.insert_loaded_model_for_test(&model, probe, true);
            daemon.model_manager = Some(manager);
        }

        /// A meeting on dictation's loaded model does not inherit the
        /// vocabulary the last dictation set on it.
        #[tokio::test]
        async fn a_meeting_on_the_resident_model_gets_no_dictation_vocabulary() {
            if !in_scratch_runtime("a_meeting_on_the_resident_model_gets_no_dictation_vocabulary") {
                return;
            }
            let dir = TempDir::new().unwrap();
            let config = config_with(
                &dir.path().join("unused.txt"),
                "[vocabulary]\nterms = [\"Voxtype\"]",
            );
            let mut daemon = Daemon::new(config, None);
            let probe = Arc::new(VocabularyProbe::default());
            load_whisper_model(&mut daemon, probe.clone());

            daemon.get_transcriber_for_recording(None).await.unwrap();
            assert_eq!(
                probe.terms(),
                ["Voxtype"],
                "the dictation set its vocabulary"
            );

            let meeting = daemon.config.clone();
            assert!(
                daemon.resident_transcriber_for(&meeting).is_some(),
                "the meeting shares dictation's model"
            );
            assert!(
                probe.terms().is_empty(),
                "the meeting got {:?}",
                probe.terms()
            );
        }

        /// Eager processing on dictation's cached local Whisper model sends
        /// its chunks, and what is left at stop, with the recording's
        /// vocabulary.
        #[tokio::test]
        async fn eager_whisper_chunks_get_the_recording_vocabulary() {
            if !in_scratch_runtime("eager_whisper_chunks_get_the_recording_vocabulary") {
                return;
            }
            let dir = TempDir::new().unwrap();
            let config = config_with(
                &dir.path().join("unused.txt"),
                "[vocabulary]\nterms = [\"Voxtype\"]",
            );
            let mut daemon = Daemon::new(config, None);
            let probe = Arc::new(VocabularyProbe::default());
            load_whisper_model(&mut daemon, probe.clone());

            daemon.prepare_for_recording(None);
            assert!(daemon.select_eager_transcriber(None).await.is_some());
            assert_eq!(probe.terms(), ["Voxtype"]);
        }

        /// A meeting that takes dictation's model mid-dictation clears its
        /// vocabulary; the eager tail is still transcribed with the
        /// recording's terms.
        #[tokio::test]
        async fn the_eager_tail_gets_the_recording_vocabulary_after_a_meeting_clears_it() {
            if !in_scratch_runtime(
                "the_eager_tail_gets_the_recording_vocabulary_after_a_meeting_clears_it",
            ) {
                return;
            }
            let dir = TempDir::new().unwrap();
            let mut config = config_with(
                &dir.path().join("unused.txt"),
                "[vocabulary]\nterms = [\"Voxtype\"]",
            );
            config.vad.enabled = false;
            let mut daemon = Daemon::new(config, None);
            let probe = Arc::new(VocabularyProbe::default());
            load_whisper_model(&mut daemon, probe.clone());

            daemon.prepare_for_recording(None);
            let selected = daemon.select_eager_transcriber(None).await.unwrap();
            let meeting = daemon.config.clone();
            assert!(daemon.resident_transcriber_for(&meeting).is_some());
            assert!(probe.terms().is_empty(), "the meeting cleared them");

            let mut state = State::EagerRecording {
                started_at: std::time::Instant::now(),
                model_override: None,
                accumulated_audio: vec![0.2; 16_000],
                chunks_sent: 0,
                chunk_results: Vec::new(),
                tasks_in_flight: 0,
            };
            daemon.finish_eager_recording(&mut state, selected).await;

            assert_eq!(probe.transcribed_with(), [vec!["Voxtype".to_string()]]);
        }

        /// A streaming session that ends without text is recovered by a
        /// freshly built batch transcriber, which gets the recording's
        /// vocabulary like any other.
        #[tokio::test]
        async fn streaming_recovery_gets_the_recording_vocabulary() {
            if !in_scratch_runtime("streaming_recovery_gets_the_recording_vocabulary") {
                return;
            }
            let server = crate::llm::fake_server::FakeServer::start(vec![
                crate::llm::fake_server::Reply::status(200, r#"{"text":"ok"}"#),
            ]);
            let dir = TempDir::new().unwrap();
            let mut config = config_with(
                &dir.path().join("unused.txt"),
                "[vocabulary]\nterms = [\"Voxtype\"]",
            );
            config.vad.enabled = false;
            config.whisper.mode = Some(crate::config::WhisperMode::Remote);
            config.whisper.remote_endpoint = Some(format!("http://127.0.0.1:{}", server.port()));
            let mut daemon = Daemon::new(config, None);

            let mut state = streaming_state(None);
            daemon
                .recover_streaming_audio(&mut state, None, vec![0.0; 16_000])
                .await;
            let task = daemon.transcription_task.take().expect("recovery started");
            assert_eq!(task.await.unwrap().unwrap(), "ok");

            let requests = server.requests();
            assert_eq!(requests.len(), 1);
            assert!(
                requests[0]
                    .body
                    .contains("name=\"prompt\"\r\n\r\nVoxtype\r\n"),
                "no vocabulary prompt in the request"
            );
        }

        /// `probe` as dictation's streaming engine: the sliding-window
        /// adapter over it, preloaded as `[whisper] streaming = true` has it.
        fn load_streaming_model(daemon: &mut Daemon, probe: Arc<VocabularyProbe>) {
            let adapter = crate::transcribe::SlidingWindowStreamingTranscriber::new(
                probe,
                crate::transcribe::SlidingWindowConfig::default(),
            );
            daemon.transcriber_preloaded = Some(Arc::new(adapter));
        }

        /// Start a streaming session on a capture that delivers nothing.
        async fn start_streaming(daemon: &mut Daemon) {
            daemon.history_test_capture = Some(Box::new(FakeCapture(None)));
            let mut state = State::Idle;
            let (mut capture, mut handle, mut session, mut chain) = (None, None, None, None);
            assert!(
                daemon
                    .try_start_streaming(
                        &mut state,
                        &mut capture,
                        &mut handle,
                        &mut session,
                        &mut chain,
                        None,
                        false,
                    )
                    .await
            );
        }

        /// A streaming session on the preloaded engine gets the recording's
        /// vocabulary.
        #[tokio::test]
        async fn streaming_session_gets_the_recording_vocabulary() {
            if !in_scratch_runtime("streaming_session_gets_the_recording_vocabulary") {
                return;
            }
            let dir = TempDir::new().unwrap();
            let config = config_with(
                &dir.path().join("unused.txt"),
                "[vocabulary]\nterms = [\"Voxtype\"]",
            );
            let mut daemon = Daemon::new(config, None);
            let probe = Arc::new(VocabularyProbe::default());
            load_streaming_model(&mut daemon, probe.clone());

            daemon.prepare_for_recording(None);
            start_streaming(&mut daemon).await;

            assert_eq!(probe.terms(), ["Voxtype"]);
        }

        /// The terms a recovery sets on the shared streaming engine do not
        /// carry over to the next session.
        #[tokio::test]
        async fn recovery_terms_do_not_reach_the_next_streaming_session() {
            if !in_scratch_runtime("recovery_terms_do_not_reach_the_next_streaming_session") {
                return;
            }
            let dir = TempDir::new().unwrap();
            let mut config = config_with(
                &dir.path().join("unused.txt"),
                "[vocabulary]\nterms = [\"Voxtype\"]",
            );
            config.vad.enabled = false;
            let mut daemon = Daemon::new(config, None);
            let probe = Arc::new(VocabularyProbe::default());
            load_streaming_model(&mut daemon, probe.clone());

            cli_names_profile("calendar");
            daemon.prepare_for_recording(None);
            let mut state = streaming_state(None);
            daemon
                .recover_streaming_audio(&mut state, None, vec![0.0; 16_000])
                .await;
            let task = daemon.transcription_task.take().expect("recovery started");
            let _ = task.await;
            assert_eq!(probe.terms(), ["Voxtype", "PipeWire"], "the recovery");
            daemon.discard_recording_overrides();

            daemon.prepare_for_recording(None);
            start_streaming(&mut daemon).await;
            assert_eq!(probe.terms(), ["Voxtype"], "the next session");
        }

        #[tokio::test]
        async fn a_failed_or_cancelled_dictation_leaves_no_profile_behind() {
            if !in_scratch_runtime("a_failed_or_cancelled_dictation_leaves_no_profile_behind") {
                return;
            }
            let dir = TempDir::new().unwrap();
            let target = dir.path().join("dictation.txt");
            let mut daemon = Daemon::new(config(&target), None);

            // Transcription fails.
            cli_names_profile("notes");
            daemon.prepare_for_recording(None);
            prepare_transcriber(&mut daemon);
            let mut state = State::Transcribing { audio: Vec::new() };
            daemon
                .handle_transcription_result(
                    &mut state,
                    Ok(Err(crate::error::TranscribeError::InferenceFailed(
                        "synthetic".to_string(),
                    ))),
                )
                .await;
            assert!(state.is_idle());
            assert_eq!(daemon.recording_profile, None, "survived a failure");

            // The recording is cancelled.
            cli_names_profile("notes");
            daemon.prepare_for_recording(None);
            let mut state = State::Recording {
                started_at: std::time::Instant::now(),
                model_override: None,
            };
            daemon
                .cancel_requested_session(
                    &mut state, &mut None, &mut None, &mut None, &mut None, &mut None,
                )
                .await;
            assert!(state.is_idle());
            assert_eq!(daemon.recording_profile, None, "survived a cancel");

            // The next dictation names no profile and gets the defaults.
            daemon.prepare_for_recording(None);
            prepare_transcriber(&mut daemon);
            deliver(&mut daemon, "hello there").await;
            assert_eq!(
                fs::read_to_string(&target).unwrap(),
                "DEFAULT:hello there\n"
            );
        }
    }

    /// `[output.notification] on_recording_start` posts its banner once the
    /// microphone is open, so a slow notifier does not cut the start of the
    /// recording, and posts none when the microphone fails to open. Each
    /// test runs the daemon's event loop in a process of its own, with a
    /// notify-send on PATH that logs what it is asked to show. That route is
    /// Linux's; macOS posts through terminal-notifier instead.
    #[cfg(target_os = "linux")]
    mod recording_start_notice {
        use super::*;

        #[derive(Clone, Copy)]
        enum Start {
            PushToTalk,
            Toggle,
            External,
        }

        /// Notes what notify-send had been asked to show when it was opened.
        struct ProbeCapture {
            notified: PathBuf,
            at_open: Arc<std::sync::Mutex<Option<String>>>,
            opens: bool,
        }

        #[async_trait::async_trait]
        impl AudioCapture for ProbeCapture {
            async fn start(
                &mut self,
            ) -> std::result::Result<tokio::sync::mpsc::Receiver<Vec<f32>>, crate::error::AudioError>
            {
                let notified = fs::read_to_string(&self.notified).unwrap_or_default();
                *self.at_open.lock().unwrap() = Some(notified);
                if !self.opens {
                    return Err(crate::error::AudioError::Connection(
                        "synthetic".to_string(),
                    ));
                }
                let (_tx, rx) = tokio::sync::mpsc::channel(1);
                Ok(rx)
            }
            async fn stop(&mut self) -> std::result::Result<Vec<f32>, crate::error::AudioError> {
                Ok(Vec::new())
            }
            async fn get_samples(&mut self) -> Vec<f32> {
                Vec::new()
            }
        }

        async fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
            tokio::time::timeout(Duration::from_secs(10), async {
                while !done() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
        }

        async fn check(test: &str, start: Start, opens: bool) {
            let scratch = TempDir::new().unwrap();
            if !crate::test_support::own_process(
                &format!("daemon::tests::recording_start_notice::{test}"),
                |child| {
                    let bin = scratch.path().join("bin");
                    fs::create_dir_all(&bin).unwrap();
                    let sh = which::which("sh").unwrap();
                    crate::test_support::write_script(
                        &bin.join("notify-send"),
                        &format!(
                            "#!{}\nprintf '%s\\n' \"$*\" >> \"$HOME/notified\"\necho 1\n",
                            sh.display()
                        ),
                    );
                    child
                        .env("HOME", scratch.path())
                        .env("PATH", &bin)
                        .env("XDG_RUNTIME_DIR", scratch.path().join("runtime"))
                        .env("XDG_STATE_HOME", scratch.path().join("state"))
                        .env("XDG_CONFIG_HOME", scratch.path().join("config"))
                        .env("XDG_DATA_HOME", scratch.path().join("data"))
                        .env_remove("WAYLAND_DISPLAY")
                        .env_remove("DBUS_SESSION_BUS_ADDRESS")
                        .env_remove("DISPLAY");
                },
            ) {
                return;
            }

            let home = PathBuf::from(std::env::var_os("HOME").unwrap());
            let notified = home.join("notified");
            let banner = match start {
                Start::PushToTalk => "Push to Talk Active Recording...",
                Start::Toggle => "Recording Started Press hotkey again to stop",
                Start::External => "Recording Started External trigger",
            };
            let mut config = Config::default();
            config.audio.feedback.enabled = false;
            // Nothing to preload: there is no model here.
            config.whisper.on_demand_loading = true;
            config.hotkey.enabled = false;
            config.hotkey.mode = match start {
                Start::Toggle => ActivationMode::Toggle,
                Start::PushToTalk | Start::External => ActivationMode::PushToTalk,
            };
            config.tray.enabled = false;
            config.osd.enabled = false;
            config.output.notification.on_recording_start = true;
            // File output with a path skips the startup display and output
            // checks, which would otherwise post notices to the shim's log.
            config.output.mode = OutputMode::File;
            config.output.file_path = Some(home.join("dictation.txt"));
            let at_open = Arc::new(std::sync::Mutex::new(None));
            let mut daemon = Daemon::new(config, None);
            daemon.history_test_capture = Some(Box::new(ProbeCapture {
                notified: notified.clone(),
                at_open: at_open.clone(),
                opens,
            }));
            let (events, rx) = tokio::sync::mpsc::channel(1);
            daemon.test_hotkey_events = Some(rx);
            let state_file = daemon.state_file_path.clone().unwrap();

            tokio::task::LocalSet::new()
                .run_until(async {
                    let task = tokio::task::spawn_local(async move { daemon.run().await });
                    // The signal handlers are installed before the first state is written.
                    wait_for("the daemon to start", || {
                        fs::read_to_string(&state_file).is_ok_and(|state| state.trim() == "idle")
                    })
                    .await;
                    match start {
                        Start::PushToTalk | Start::Toggle => events
                            .send(HotkeyEvent::Pressed {
                                model_override: None,
                                profile_override: None,
                            })
                            .await
                            .unwrap(),
                        Start::External => {
                            assert_eq!(unsafe { libc::kill(libc::getpid(), libc::SIGUSR1) }, 0)
                        }
                    }
                    wait_for("the microphone to be opened", || {
                        at_open.lock().unwrap().is_some()
                    })
                    .await;
                    // The event loop handles one event at a time, so once it
                    // has taken this cancel, the start handler has returned
                    // and everything it posted is in the log.
                    events.send(HotkeyEvent::Cancel).await.unwrap();
                    wait_for("the start handler to return", || {
                        events.capacity() == events.max_capacity()
                    })
                    .await;
                    task.abort();
                    assert!(
                        matches!(task.await, Err(e) if e.is_cancelled()),
                        "the daemon task ended before it was aborted"
                    );
                })
                .await;

            let log = fs::read_to_string(&notified).unwrap_or_default();
            let at_open = at_open.lock().unwrap().clone().unwrap();
            assert!(
                !at_open.contains(banner),
                "the banner was posted before the microphone opened:\n{at_open}"
            );
            if opens {
                assert_eq!(
                    log.matches(banner).count(),
                    1,
                    "the banner was not posted once:\n{log}"
                );
            } else {
                assert!(
                    log.contains("could not open the microphone"),
                    "no capture failure notice:\n{log}"
                );
                assert!(
                    !log.contains(banner),
                    "a banner was posted for a microphone that did not open:\n{log}"
                );
            }
        }

        #[tokio::test]
        async fn push_to_talk_banner_follows_the_microphone() {
            check(
                "push_to_talk_banner_follows_the_microphone",
                Start::PushToTalk,
                true,
            )
            .await;
        }

        #[tokio::test]
        async fn toggle_banner_follows_the_microphone() {
            check("toggle_banner_follows_the_microphone", Start::Toggle, true).await;
        }

        #[tokio::test]
        async fn external_trigger_banner_follows_the_microphone() {
            check(
                "external_trigger_banner_follows_the_microphone",
                Start::External,
                true,
            )
            .await;
        }

        #[tokio::test]
        async fn push_to_talk_without_a_microphone_posts_no_banner() {
            check(
                "push_to_talk_without_a_microphone_posts_no_banner",
                Start::PushToTalk,
                false,
            )
            .await;
        }

        #[tokio::test]
        async fn toggle_without_a_microphone_posts_no_banner() {
            check(
                "toggle_without_a_microphone_posts_no_banner",
                Start::Toggle,
                false,
            )
            .await;
        }

        #[tokio::test]
        async fn external_trigger_without_a_microphone_posts_no_banner() {
            check(
                "external_trigger_without_a_microphone_posts_no_banner",
                Start::External,
                false,
            )
            .await;
        }
    }

    /// Output config whose hooks log to `log`, noting whether `target`
    /// existed when each ran, so tests can see order relative to the write.
    fn hooked_output_config(log: &Path, target: &Path) -> crate::config::OutputConfig {
        let hook = |name: &str| {
            format!(
                "if [ -e '{t}' ]; then echo {name}:file >> '{l}'; else echo {name}:nofile >> '{l}'; fi",
                t = target.display(),
                l = log.display()
            )
        };
        crate::config::OutputConfig {
            pre_output_command: Some(hook("pre")),
            post_output_command: Some(hook("post")),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn file_output_runs_the_hooks_around_the_write() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("out.txt");
        let log = dir.path().join("hooks.log");
        let cfg = hooked_output_config(&log, &target);

        let delivery = deliver_to_file(&target, "hello", &cfg, &[]).await;

        assert_eq!(delivery, FileDelivery::Written);
        assert_eq!(fs::read_to_string(&target).unwrap(), "hello\n");
        // pre ran before the file existed, post after it was written.
        assert_eq!(fs::read_to_string(&log).unwrap(), "pre:nofile\npost:file\n");
    }

    #[tokio::test]
    async fn failed_file_write_falls_back_and_still_resets_the_submap() {
        let dir = TempDir::new().unwrap();
        // A parent that is a regular file fails even for root, unlike a
        // read-only directory.
        let blocker = dir.path().join("not-a-dir");
        fs::write(&blocker, "").unwrap();
        let target = blocker.join("out.txt");
        let log = dir.path().join("hooks.log");
        let cfg = hooked_output_config(&log, &target);
        let got = Arc::new(std::sync::Mutex::new(None));
        let fallback: Vec<Box<dyn TextOutput>> = vec![Box::new(RecordingOutput {
            got: got.clone(),
            succeed: true,
        })];

        let delivery = deliver_to_file(&target, "rescue me", &cfg, &fallback).await;

        assert!(
            matches!(delivery, FileDelivery::FellBack(_)),
            "{delivery:?}"
        );
        assert_eq!(got.lock().unwrap().as_deref(), Some("rescue me"));
        assert_eq!(
            fs::read_to_string(&log).unwrap(),
            "pre:nofile\npost:nofile\n"
        );
    }

    #[tokio::test]
    async fn failed_file_write_without_fallback_reports_the_loss() {
        let dir = TempDir::new().unwrap();
        let blocker = dir.path().join("not-a-dir");
        fs::write(&blocker, "").unwrap();
        let target = blocker.join("out.txt");
        let log = dir.path().join("hooks.log");
        let cfg = hooked_output_config(&log, &target);

        let delivery = deliver_to_file(&target, "gone", &cfg, &[]).await;

        assert!(matches!(delivery, FileDelivery::Lost(_)), "{delivery:?}");
        // The post hook runs even when nothing was delivered.
        assert_eq!(
            fs::read_to_string(&log).unwrap(),
            "pre:nofile\npost:nofile\n"
        );
    }

    #[tokio::test]
    async fn failed_file_write_with_failing_fallback_reports_the_loss() {
        let dir = TempDir::new().unwrap();
        let blocker = dir.path().join("not-a-dir");
        fs::write(&blocker, "").unwrap();
        let target = blocker.join("out.txt");
        let cfg = crate::config::OutputConfig::default();
        let got = Arc::new(std::sync::Mutex::new(None));
        let fallback: Vec<Box<dyn TextOutput>> = vec![Box::new(RecordingOutput {
            got: got.clone(),
            succeed: false,
        })];

        let delivery = deliver_to_file(&target, "gone", &cfg, &fallback).await;

        assert!(matches!(delivery, FileDelivery::Lost(_)), "{delivery:?}");
        assert_eq!(got.lock().unwrap().as_deref(), Some("gone"));
    }

    /// A cancel issued before a start/stop signal is applied first when the
    /// daemon has a live session, so `record cancel; record start` records
    /// again instead of the start landing on the session being cancelled.
    fn history_daemon(dir: &Path) -> Daemon {
        let mut config = Config::default();
        config.audio.feedback.enabled = false;
        config.state_file = None;
        config.history.enabled = true;
        let mut daemon = Daemon::new(config.clone(), None);
        daemon.history = Arc::new(std::sync::Mutex::new(
            crate::history::recorder::Recorder::with_paths(
                config.history.clone(),
                dir.join("history"),
                dir.join("meetings").join("index.db"),
            ),
        ));
        daemon
    }

    async fn wait_for_entries(dir: &Path, n: usize) -> Vec<crate::history::HistoryEntry> {
        let store = crate::history::HistoryStore::at(dir.join("history"));
        for _ in 0..200 {
            let all = store.all().unwrap();
            if all.len() >= n {
                return all;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("history entries never appeared");
    }

    #[tokio::test]
    async fn every_dictation_outcome_lands_in_history_once_idle() {
        use crate::history::{EndedBy, Outcome};
        let t = tempfile::tempdir().unwrap();
        let mut daemon = history_daemon(t.path());
        let recording = State::Recording {
            started_at: std::time::Instant::now(),
            model_override: None,
        };

        // Delivered.
        daemon.begin_osd_session(&recording);
        daemon.history_note(|p| p.texts("um hello there", "Hello there."));
        daemon.publish_osd_text_outcome("Hello there.");
        daemon.update_state("idle");
        // Cancelled.
        daemon.begin_osd_session(&recording);
        daemon.publish_osd_outcome(osd::session::OutcomeKind::Cancelled, 0);
        daemon.update_state("idle");
        // Cut off by max_duration_secs, then no speech.
        daemon.begin_osd_session(&recording);
        daemon.osd_limit_reached = true;
        daemon.publish_osd_outcome(osd::session::OutcomeKind::NoSpeech, 0);
        daemon.update_state("idle");

        let entries = wait_for_entries(t.path(), 3).await;
        let mut by_outcome: Vec<_> = entries.iter().map(|e| (e.outcome, e.ended_by)).collect();
        by_outcome.sort_by_key(|(o, _)| o.as_str());
        assert_eq!(
            by_outcome,
            vec![
                (Outcome::Cancelled, EndedBy::Cancelled),
                (Outcome::Delivered, EndedBy::Released),
                (Outcome::NoSpeech, EndedBy::Timeout),
            ]
        );
        let delivered = entries
            .iter()
            .find(|e| e.outcome == Outcome::Delivered)
            .unwrap();
        assert_eq!(delivered.raw_text, "um hello there");
        assert_eq!(delivered.text, "Hello there.");
        assert!(!delivered.edits.is_empty());
        assert_eq!(delivered.trigger, crate::history::Trigger::Hotkey);
        assert!(!delivered.engine.is_empty());

        // Idle again with nothing in flight writes nothing more.
        daemon.update_state("idle");
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(
            crate::history::HistoryStore::at(t.path().join("history"))
                .all()
                .unwrap()
                .len(),
            3
        );
    }

    #[tokio::test]
    async fn history_keeps_actual_transcriber_metadata_after_an_inference_error() {
        struct ReportedMetadata;
        impl Transcriber for ReportedMetadata {
            fn transcribe(
                &self,
                _: &[f32],
            ) -> std::result::Result<String, crate::error::TranscribeError> {
                panic!("The completion fixture must not perform inference")
            }
            fn runtime_metadata(&self) -> crate::transcribe::RuntimeMetadata {
                crate::transcribe::RuntimeMetadata {
                    model: Some("actual-fixture.gguf".into()),
                    backend: Some("fixture-cpu".into()),
                    model_load_ms: Some(17),
                }
            }
        }
        let fixture = tempfile::tempdir().unwrap();
        let mut daemon = history_daemon(fixture.path());
        daemon.begin_osd_session(&State::Recording {
            started_at: std::time::Instant::now(),
            model_override: None,
        });
        daemon.active_transcriber = Some(Arc::new(ReportedMetadata));
        let mut state = State::Transcribing { audio: Vec::new() };
        daemon
            .handle_transcription_result(
                &mut state,
                Ok(Err(crate::error::TranscribeError::InferenceFailed(
                    "synthetic inference failure".into(),
                ))),
            )
            .await;
        let entries = wait_for_entries(fixture.path(), 1).await;
        assert_eq!(entries[0].model, "actual-fixture.gguf");
        assert_eq!(entries[0].backend.as_deref(), Some("fixture-cpu"));
        assert_eq!(entries[0].model_load_ms, Some(17));
        assert_eq!(
            entries[0].outcome,
            crate::history::Outcome::TranscriptionFailed
        );
        assert!(!entries[0].delivered);
    }

    #[tokio::test]
    async fn history_cancelled_before_inference_does_not_invent_a_backend() {
        let fixture = tempfile::tempdir().unwrap();
        let mut daemon = history_daemon(fixture.path());
        daemon.begin_osd_session(&State::Recording {
            started_at: std::time::Instant::now(),
            model_override: None,
        });
        daemon.publish_osd_outcome(osd::session::OutcomeKind::Cancelled, 0);
        daemon.update_state("idle");
        let entries = wait_for_entries(fixture.path(), 1).await;
        assert!(
            entries[0].backend.is_none(),
            "A binary capability is not evidence that an inference backend ran"
        );
        assert!(entries[0].model_load_ms.is_none());
        assert_eq!(entries[0].outcome, crate::history::Outcome::Cancelled);
    }

    #[tokio::test]
    async fn history_keeps_configured_language_for_a_cancelled_dictation() {
        let t = tempfile::tempdir().unwrap();
        let mut daemon = history_daemon(t.path());
        daemon.config.engine = crate::config::TranscriptionEngine::Whisper;
        daemon.config.whisper.language = crate::config::LanguageConfig::Single("de".into());
        daemon.begin_osd_session(&State::Recording {
            started_at: std::time::Instant::now(),
            model_override: None,
        });
        daemon.publish_osd_outcome(osd::session::OutcomeKind::Cancelled, 0);
        daemon.update_state("idle");
        let entries = wait_for_entries(t.path(), 1).await;
        assert_eq!(entries[0].language.as_deref(), Some("de"));
    }

    #[tokio::test]
    async fn history_keeps_configured_language_after_file_delivery() {
        const PROBE: &str = "configured-language-file-delivery";
        if std::env::var("VOXTYPE_HISTORY_METADATA_PROBE").as_deref() != Ok(PROBE) {
            // Run the actual completion path with a private runtime and no
            // inherited desktop, config, signal sentinels or output helpers.
            let fixture = tempfile::tempdir().unwrap();
            let runtime = fixture.path().join("runtime");
            std::fs::create_dir(&runtime).unwrap();
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "daemon::tests::history_keeps_configured_language_after_file_delivery",
                    "--nocapture",
                ])
                .env_clear()
                .env("HOME", fixture.path())
                .env("XDG_CONFIG_HOME", fixture.path().join("config"))
                .env("XDG_DATA_HOME", fixture.path().join("data"))
                .env("XDG_RUNTIME_DIR", runtime)
                .env("TMPDIR", fixture.path())
                .env("RUST_MIN_STACK", "16777216")
                .env("VOXTYPE_HISTORY_METADATA_PROBE", PROBE)
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}{}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            return;
        }
        let fixture = tempfile::tempdir().unwrap();
        let mut daemon = history_daemon(fixture.path());
        daemon.config.engine = crate::config::TranscriptionEngine::Whisper;
        daemon.config.whisper.language = crate::config::LanguageConfig::Single("de".into());
        daemon.config.output.mode = crate::config::OutputMode::File;
        daemon.config.output.file_path = Some(fixture.path().join("transcript.txt"));
        daemon.config.output.fallback_to_clipboard = false;
        daemon.config.output.notification.on_transcription = false;
        daemon.begin_osd_session(&State::Recording {
            started_at: std::time::Instant::now(),
            model_override: None,
        });
        let mut state = State::Transcribing { audio: Vec::new() };
        daemon
            .handle_transcription_result(&mut state, Ok(Ok("synthetic invoice".into())))
            .await;
        let entries = wait_for_entries(fixture.path(), 1).await;
        assert_eq!(entries[0].language.as_deref(), Some("de"));
        assert_eq!(entries[0].raw_text, "synthetic invoice");
        assert_eq!(entries[0].output.as_ref().unwrap().mode, "file");
        assert!(entries[0].delivered);
    }

    #[tokio::test]
    async fn history_records_the_text_as_it_was_delivered() {
        const PROBE: &str = "delivered-text";
        if std::env::var("VOXTYPE_HISTORY_METADATA_PROBE").as_deref() != Ok(PROBE) {
            // The real completion path, with a private runtime and no
            // inherited desktop, config or output helpers.
            let fixture = tempfile::tempdir().unwrap();
            let runtime = fixture.path().join("runtime");
            std::fs::create_dir(&runtime).unwrap();
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "daemon::tests::history_records_the_text_as_it_was_delivered",
                    "--nocapture",
                ])
                .env_clear()
                .env("HOME", fixture.path())
                .env("XDG_CONFIG_HOME", fixture.path().join("config"))
                .env("XDG_DATA_HOME", fixture.path().join("data"))
                .env("XDG_RUNTIME_DIR", runtime)
                .env("TMPDIR", fixture.path())
                .env("RUST_MIN_STACK", "16777216")
                .env("VOXTYPE_HISTORY_METADATA_PROBE", PROBE)
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}{}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            return;
        }
        // Curly quotes and an apostrophe, which the output chain straightens
        // for the keyboard tools, and a dash it leaves alone.
        const HEARD: &str = "He said \u{201C}hello\u{201D} \u{2014} it\u{2019}s fine.";
        const TYPED: &str = "He said \"hello\" \u{2014} it's fine.";

        let fixture = tempfile::tempdir().unwrap();
        let mut daemon = history_daemon(fixture.path());
        daemon.config.engine = crate::config::TranscriptionEngine::Whisper;
        daemon.config.output.wait_for_modifier_release = false;
        daemon.config.output.notification.on_transcription = false;
        daemon.config.text.spoken_punctuation = false;
        let got = Arc::new(std::sync::Mutex::new(None));
        daemon.history_test_output_chain = Some(vec![Box::new(RecordingOutput {
            got: got.clone(),
            succeed: true,
        })]);
        daemon.begin_osd_session(&State::Recording {
            started_at: std::time::Instant::now(),
            model_override: None,
        });
        let mut state = State::Transcribing { audio: Vec::new() };
        daemon
            .handle_transcription_result(&mut state, Ok(Ok(HEARD.into())))
            .await;

        let typed = got.lock().unwrap().clone().expect("nothing was delivered");
        assert_eq!(
            typed, TYPED,
            "the fixture's expectation of the output chain"
        );
        let entries = wait_for_entries(fixture.path(), 1).await;
        let entry = &entries[0];
        assert!(entry.delivered);
        assert_eq!(entry.text, typed, "history differs from what was typed");
        assert_eq!(entry.best_text(), typed, "Copy would not reproduce it");
        assert_eq!(entry.raw_text, HEARD, "the engine's wording must be kept");
        assert!(
            !entry.edits.is_empty(),
            "the change from heard to typed is an automatic edit"
        );
    }

    /// History is where the user chose to keep dictated words; the log is
    /// not. A dictation recorded to history is in the day file and, at info
    /// (the level the daemon and its systemd unit run at), nowhere in the
    /// log, and a history write that fails says so without quoting the
    /// dictation it lost. The rest of the history code is covered the same
    /// way by `tests/history_privacy.rs`.
    ///
    /// Runs in a process of its own so the capture is the process's
    /// subscriber: the recorder writes, and warns, on a blocking thread.
    #[tokio::test]
    async fn history_keeps_the_words_and_the_log_at_info_does_not() {
        let scratch = TempDir::new().unwrap();
        if !crate::test_support::own_process(
            "daemon::tests::history_keeps_the_words_and_the_log_at_info_does_not",
            |child| {
                child
                    .env("HOME", scratch.path())
                    .env("XDG_RUNTIME_DIR", scratch.path().join("runtime"))
                    .env("XDG_STATE_HOME", scratch.path().join("state"))
                    .env("XDG_CONFIG_HOME", scratch.path().join("config"))
                    .env("XDG_DATA_HOME", scratch.path().join("data"))
                    .env("RUST_MIN_STACK", "16777216")
                    .env_remove("DBUS_SESSION_BUS_ADDRESS")
                    .env_remove("WAYLAND_DISPLAY")
                    .env_remove("DISPLAY");
            },
        ) {
            return;
        }
        let capture = crate::test_support::LogCapture::for_process(tracing::Level::INFO);

        const KEPT: &str = "meet me at the quarry at nine";
        const LOST: &str = "the harbour master has the invoice";
        let fixture = tempfile::tempdir().unwrap();
        let history_dir = fixture.path().join("history");
        let mut daemon = history_daemon(fixture.path());
        daemon.config.engine = crate::config::TranscriptionEngine::Whisper;
        daemon.config.output.wait_for_modifier_release = false;
        daemon.config.output.notification.on_transcription = false;
        let (finished, receiver) = std::sync::mpsc::channel();
        daemon.history.lock().unwrap().test_finished = Some(finished);
        let receiver = Arc::new(std::sync::Mutex::new(receiver));

        for spoken in [KEPT, LOST] {
            if spoken == LOST {
                // The store refuses a symlinked directory, so this write
                // fails and the recorder has to say so.
                let moved = fixture.path().join("history-moved");
                std::fs::rename(&history_dir, &moved).unwrap();
                std::os::unix::fs::symlink(&moved, &history_dir).unwrap();
            }
            let got = Arc::new(std::sync::Mutex::new(None));
            daemon.history_test_output_chain = Some(vec![Box::new(RecordingOutput {
                got: got.clone(),
                succeed: true,
            })]);
            daemon.begin_osd_session(&State::Recording {
                started_at: std::time::Instant::now(),
                model_override: None,
            });
            let mut state = State::Transcribing { audio: Vec::new() };
            daemon
                .handle_transcription_result(&mut state, Ok(Ok(spoken.to_string())))
                .await;
            assert!(
                got.lock().unwrap().is_some(),
                "{spoken:?} was not delivered"
            );
            let receiver = receiver.clone();
            tokio::task::spawn_blocking(move || {
                receiver
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .expect("the history write never finished")
            })
            .await
            .unwrap();
        }

        let kept = crate::history::HistoryStore::at(fixture.path().join("history-moved"))
            .all()
            .unwrap();
        assert_eq!(kept.len(), 1, "one dictation recorded, one write refused");
        assert_eq!(kept[0].raw_text, KEPT, "history keeps the words");

        let logged = capture.text();
        for line in [
            "Transcribed 29 chars (whisper engine)",
            "Transcribed 34 chars (whisper engine)",
            "Could not record dictation history",
        ] {
            assert!(logged.contains(line), "{line:?} not logged:\n{logged}");
        }
        let lowered = logged.to_lowercase();
        for words in ["meet me", "quarry", "at nine", "harbour", "invoice"] {
            assert!(
                !lowered.contains(words),
                "dictated text ({words:?}) in the log at info:\n{logged}"
            );
        }
    }

    #[tokio::test]
    async fn history_delivered_text_is_untouched_when_delivery_changes_nothing() {
        let mut pending = crate::history::recorder::Recorder::with_paths(
            crate::config::HistoryConfig {
                enabled: true,
                ..Default::default()
            },
            std::env::temp_dir().join("voxtype-unused-history"),
            std::env::temp_dir().join("voxtype-unused-index.db"),
        )
        .begin()
        .expect("history is on");
        pending.texts("um plain text", "Plain text.");
        let edits = pending.entry.edits.clone();
        pending.delivered_text("Plain text.");
        assert_eq!(pending.entry.text, "Plain text.");
        assert_eq!(pending.entry.edits, edits);
        pending.delivered_text("Plain 'text'.");
        assert_eq!(pending.entry.text, "Plain 'text'.");
        assert_eq!(pending.entry.raw_text, "um plain text");
    }

    #[tokio::test]
    async fn history_off_records_nothing() {
        let t = tempfile::tempdir().unwrap();
        let mut daemon = history_daemon(t.path());
        daemon.history = Arc::new(std::sync::Mutex::new(
            crate::history::recorder::Recorder::with_paths(
                crate::config::HistoryConfig::default(),
                t.path().join("history"),
                t.path().join("index.db"),
            ),
        ));
        daemon.begin_osd_session(&State::Recording {
            started_at: std::time::Instant::now(),
            model_override: None,
        });
        daemon.publish_osd_text_outcome("secret");
        daemon.update_state("idle");
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!t.path().join("history").exists());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn history_excludes_delivery_destination_before_post_hook_restores_focus() {
        const NAME: &str =
            "daemon::tests::history_excludes_delivery_destination_before_post_hook_restores_focus";
        if std::env::var_os("VOXTYPE_HISTORY_FOCUS_CHILD").is_none() {
            for mode in ["batch", "streaming", "file-fallback", "allowed", "unknown"] {
                let root = tempfile::tempdir().unwrap();
                let bin = root.path().join("bin");
                let runtime = root.path().join("runtime");
                std::fs::create_dir(&bin).unwrap();
                std::fs::create_dir(&runtime).unwrap();
                for name in ["sh", "cat", "which"] {
                    std::os::unix::fs::symlink(which::which(name).unwrap(), bin.join(name))
                        .unwrap();
                }
                let shell = which::which("sh").unwrap();
                // The clipboard tool: wl-copy on Linux, pbcopy on macOS.
                for name in ["wl-copy", "pbcopy"] {
                    crate::test_support::write_script(&bin.join(name), &format!(
                    "#!{}\ncat \"$HOME/focus\" > \"$HOME/delivered-app\"\ncat > \"$HOME/captured-text\"\n", shell.display()));
                }
                let result = tokio::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", NAME, "--nocapture"])
                    .env_clear()
                    .env("HOME", root.path())
                    .env("TMPDIR", root.path())
                    .env("PATH", &bin)
                    .env("XDG_RUNTIME_DIR", &runtime)
                    .env("XDG_CONFIG_HOME", root.path().join("config"))
                    .env("XDG_DATA_HOME", root.path().join("data"))
                    .env("NIRI_SOCKET", runtime.join("synthetic-focus.sock"))
                    .env("WAYLAND_DISPLAY", "synthetic-no-display-socket")
                    .env("RUST_MIN_STACK", "16777216")
                    .env("VOXTYPE_HISTORY_FOCUS_CHILD", "1")
                    .env("VOXTYPE_HISTORY_FOCUS_MODE", mode)
                    .kill_on_drop(true)
                    .output()
                    .await
                    .unwrap();
                assert!(
                    result.status.success(),
                    "{mode}: {}{}",
                    String::from_utf8_lossy(&result.stdout),
                    String::from_utf8_lossy(&result.stderr)
                );
            }
            return;
        }
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        let root = PathBuf::from(std::env::var_os("HOME").unwrap());
        let focus = root.join("focus");
        std::fs::write(&focus, "synthetic-editor").unwrap();
        let listener =
            tokio::net::UnixListener::bind(std::env::var_os("NIRI_SOCKET").unwrap()).unwrap();
        let start_observed = Arc::new(tokio::sync::Notify::new());
        let signal = start_observed.clone();
        let server = tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let mut stream = tokio::io::BufReader::new(stream);
                let mut request = String::new();
                stream.read_line(&mut request).await.unwrap();
                assert_eq!(request, "\"FocusedWindow\"\n");
                let app = std::fs::read_to_string(&focus).unwrap();
                let reply = serde_json::json!({"Ok":{"FocusedWindow":{"app_id":app,"title":"Synthetic fixture"}}});
                stream
                    .get_mut()
                    .write_all(format!("{reply}\n").as_bytes())
                    .await
                    .unwrap();
                signal.notify_one();
            }
        });
        let mut daemon = history_daemon(&root);
        daemon.config.output.mode = crate::config::OutputMode::Clipboard;
        daemon.config.output.append_text = None;
        daemon.config.output.wait_for_modifier_release = false;
        daemon.config.output.notification.on_transcription = false;
        let mode = std::env::var("VOXTYPE_HISTORY_FOCUS_MODE").unwrap();
        let destination = match mode.as_str() {
            "allowed" => "synthetic-destination",
            "unknown" => "",
            _ => "Bitwarden",
        };
        daemon.config.output.pre_output_command =
            Some(format!("printf '%s' '{destination}' > \"$HOME/focus\""));
        daemon.config.output.post_output_command =
            Some("printf synthetic-editor > \"$HOME/focus\"".into());
        if mode == "file-fallback" {
            std::fs::write(root.join("blocked-parent"), "synthetic non-directory").unwrap();
            daemon.config.output.mode = crate::config::OutputMode::File;
            daemon.config.output.file_path = Some(root.join("blocked-parent/transcript.txt"));
            daemon.config.output.fallback_to_clipboard = true;
        }
        let (finished, receiver) = std::sync::mpsc::channel();
        daemon.history.lock().unwrap().test_finished = Some(finished);
        daemon.begin_osd_session(&State::Recording {
            started_at: std::time::Instant::now(),
            model_override: None,
        });
        tokio::time::timeout(Duration::from_secs(5), start_observed.notified())
            .await
            .unwrap();
        let mut state = State::Transcribing { audio: Vec::new() };
        if mode == "streaming" {
            let chain = output::create_output_chain(&daemon.config.output);
            let mut session =
                StreamingSession::new(0).with_history_context(daemon.history_context());
            session
                .commit_segment(
                    &chain,
                    "synthetic sensitive words",
                    None,
                    daemon.config.output.pre_output_command.as_deref(),
                    daemon.config.output.post_output_command.as_deref(),
                )
                .await
                .unwrap();
            daemon.history_note(|pending| {
                pending.texts("synthetic sensitive words", session.finalized_text())
            });
            daemon.publish_osd_text_outcome(session.finalized_text());
            daemon.update_state("idle");
        } else {
            daemon
                .handle_transcription_result(&mut state, Ok(Ok("synthetic sensitive words".into())))
                .await;
        }
        tokio::task::spawn_blocking(move || receiver.recv_timeout(Duration::from_secs(5)).unwrap())
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("delivered-app")).unwrap(),
            destination
        );
        assert_eq!(
            std::fs::read_to_string(root.join("focus")).unwrap(),
            "synthetic-editor"
        );
        assert!(!std::fs::read_to_string(root.join("captured-text"))
            .unwrap()
            .is_empty());
        server.abort();
        let entries = crate::history::HistoryStore::at(root.join("history"))
            .all()
            .unwrap();
        if mode == "allowed" || mode == "unknown" {
            assert_eq!(entries.len(), 1);
            assert_eq!(
                entries[0].app.as_deref(),
                if mode == "allowed" {
                    Some(destination)
                } else {
                    None
                }
            );
            assert!(entries[0].window_title.is_none());
        } else {
            assert!(
                entries.is_empty(),
                "excluded delivery was retained after the output hook restored an allowed focus"
            );
            assert!(!root.join("meetings/index.db").exists());
        }
    }

    #[test]
    fn pending_cancel_applies_to_live_sessions_only() {
        let now = std::time::Instant::now();
        let live = [
            State::Recording {
                started_at: now,
                model_override: None,
            },
            State::EagerRecording {
                started_at: now,
                model_override: None,
                accumulated_audio: Vec::new(),
                chunks_sent: 0,
                chunk_results: Vec::new(),
                tasks_in_flight: 0,
            },
            State::Streaming {
                started_at: now,
                model_override: None,
                partial_buffer: String::new(),
                finalized_text: String::new(),
                typed_chars: 0,
                file_output_path: None,
            },
            State::Transcribing { audio: Vec::new() },
        ];
        for state in &live {
            assert!(cancel_applies_to(state), "{state}");
        }

        // Idle triggers are consumed at the next capture start (#606);
        // output is already on its way and has no cancel path.
        assert!(!cancel_applies_to(&State::Idle));
        assert!(!cancel_applies_to(&State::Outputting {
            text: String::new()
        }));
    }

    struct FixedTranscriber(&'static str);

    impl Transcriber for FixedTranscriber {
        fn transcribe(&self, _samples: &[f32]) -> TranscriptionResult {
            Ok(self.0.to_string())
        }
    }

    /// A transcriber that holds each call until the test lets it through,
    /// standing in for an engine busy with a long meeting chunk.
    struct HeldTranscriber(std::sync::Mutex<std::sync::mpsc::Receiver<()>>);

    impl Transcriber for HeldTranscriber {
        fn transcribe(&self, _samples: &[f32]) -> TranscriptionResult {
            self.0
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(20))
                .expect("the test releases every call");
            Ok("line".to_string())
        }
    }

    const WORKER_CRASH_ENV: &str = "VOXTYPE_TEST_WORKER_CRASH_DIR";

    /// Names each utterance by its pitch, to the nearest 100 Hz ("p300"),
    /// so a transcript shows exactly which audio was transcribed, and how
    /// often. From `hang_from` Hz up it never returns, like an engine stuck
    /// in a GPU driver.
    struct PitchNamer {
        hang_from: f32,
    }

    impl Transcriber for PitchNamer {
        fn short_clips_are_cheap(&self) -> bool {
            true
        }

        fn transcribe(&self, samples: &[f32]) -> TranscriptionResult {
            let first = samples.iter().position(|s| s.abs() > 0.05);
            let last = samples.iter().rposition(|s| s.abs() > 0.05);
            let (Some(first), Some(last)) = (first, last) else {
                return Ok(String::new());
            };
            let voiced = &samples[first..=last];
            let crossings = voiced
                .windows(2)
                .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
                .count();
            let pitch = crossings as f32 * 16_000.0 / voiced.len() as f32 / 2.0;
            let pitch = (pitch / 100.0).round() * 100.0;
            if pitch >= self.hang_from {
                loop {
                    std::thread::sleep(Duration::from_secs(60));
                }
            }
            Ok(format!("p{pitch}"))
        }
    }

    /// `secs` of microphone audio with one utterance at `pitch` Hz, from
    /// half a second in to a second before the end.
    fn utterance(secs: f32, pitch: f32) -> Vec<f32> {
        (0..(secs * 16_000.0) as usize)
            .map(|i| {
                let t = i as f32 / 16_000.0;
                if t >= 0.5 && t < secs - 1.0 {
                    0.5 * (2.0 * std::f32::consts::PI * pitch * t).sin()
                } else {
                    0.0
                }
            })
            .collect()
    }

    fn crash_meeting_config(root: &std::path::Path) -> meeting::MeetingConfig {
        meeting::MeetingConfig {
            enabled: true,
            chunk_duration_secs: 5,
            storage: StorageConfig {
                storage_path: root.join("meetings"),
                retain_audio: false,
                max_meetings: 0,
                my_name: None,
            },
            ..Default::default()
        }
    }

    /// The daemon that gets killed. Two chunks are transcribed and dropped
    /// from the spool; two more are on the worker, one stuck in the engine
    /// and one queued behind it; a partial chunk is still buffered.
    #[test]
    #[ignore = "the crashing daemon of a_meeting_killed_with_pairs_on_the_worker_loses_and_repeats_nothing"]
    fn worker_crash_child() {
        let Some(root) = std::env::var_os(WORKER_CRASH_ENV).map(PathBuf::from) else {
            return;
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut config = Config::default();
            config.audio.feedback.enabled = false;
            config.state_file = None;
            config.meeting.status_notifications = "never".to_string();
            config.meeting.chunk_duration_secs = 5;
            let mut daemon = Daemon::new(config, None);

            let (tx, rx) = meeting::event_channel();
            let mut running = MeetingDaemon::for_test(
                crash_meeting_config(&root),
                Arc::new(PitchNamer { hang_from: 700.0 }),
                None,
                tx,
            );
            running.enable_checkpoints();
            let id = running.start(Some("Call".to_string()), None).await.unwrap();
            let worker = MeetingWorker::spawn(running).map_err(|f| f.0).unwrap();
            daemon.meeting_daemon = Some(worker.clone());
            daemon.meeting_event_rx = Some(rx);
            daemon.meeting_spool =
                Some(meeting::spool::Spool::create(&meeting::spool::default_dir(), &id).unwrap());

            daemon.meeting_samples_arrived(utterance(5.0, 300.0), Vec::new());
            daemon.meeting_samples_arrived(utterance(5.0, 500.0), Vec::new());
            daemon.process_buffered_meeting_audio(false).await;
            worker.quiesce().await;
            let rx = daemon.meeting_event_rx.as_mut().unwrap();
            let events: Vec<MeetingEvent> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
            for event in events {
                if let MeetingEvent::PairProcessed(outcome) = event {
                    daemon.on_pair_processed(outcome).await;
                }
            }

            daemon.meeting_samples_arrived(utterance(5.0, 700.0), Vec::new());
            daemon.meeting_samples_arrived(utterance(5.0, 900.0), Vec::new());
            daemon.meeting_samples_arrived(utterance(2.5, 1100.0), Vec::new());
            daemon.process_buffered_meeting_audio(false).await;
            assert_eq!(worker.pending(), meeting::worker::MAX_PENDING_PAIRS);
            std::fs::write(root.join("ready"), id.to_string()).unwrap();
            loop {
                std::thread::sleep(Duration::from_secs(1));
            }
        });
    }

    /// kill -9 while the worker holds two pairs (one in the engine, one
    /// queued) and a partial chunk is buffered: the restarted daemon finds
    /// all three in the spool, and the two the worker had finished are
    /// neither lost nor transcribed again.
    #[tokio::test]
    async fn a_meeting_killed_with_pairs_on_the_worker_loses_and_repeats_nothing() {
        let root = TempDir::new().unwrap();
        let run = root.path().join("run");
        std::fs::create_dir_all(&run).unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "daemon::tests::worker_crash_child", "--ignored"])
            .env(WORKER_CRASH_ENV, root.path())
            .env("XDG_RUNTIME_DIR", &run)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while !root.path().join("ready").exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "the recording daemon never got going"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        child.kill().unwrap();
        child.wait().unwrap();

        let config = crash_meeting_config(root.path());
        let storage = meeting::MeetingStorage::open(config.storage.clone()).unwrap();
        let spool_dir = run.join("voxtype").join(meeting::spool::SPOOL_DIR);
        let plan = meeting::live::find_resumable(&storage, &spool_dir, meeting::live::unix_ms())
            .expect("a meeting killed moments ago is carried on");
        assert_eq!(plan.checkpoint.chunks_processed, 2);

        let (tx, _rx) = meeting::event_channel();
        let mut resumed = MeetingDaemon::for_test(
            config.clone(),
            Arc::new(PitchNamer {
                hang_from: f32::INFINITY,
            }),
            None,
            tx,
        );
        resumed.enable_checkpoints();
        resumed.resume_from(&plan).await.unwrap();
        // As the daemon does: the spooled audio first, in chunks.
        let (mut mic, _) = plan.spooled_audio();
        let chunk = 5 * 16_000;
        while mic.len() >= chunk {
            let cut =
                meeting::chunk::chunk_cut_point(&mic, &[], chunk, 16_000, config.vad_threshold);
            let pair: Vec<f32> = mic.drain(..cut).collect();
            resumed.process_pair(pair, Vec::new()).await;
        }
        resumed.process_pair(mic, Vec::new()).await;
        resumed.stop().await.unwrap();

        let transcript = storage.load_transcript(&plan.meeting_id).unwrap();
        let lines: Vec<&str> = transcript
            .segments
            .iter()
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(lines, ["p300", "p500", "p700", "p900", "p1100"]);
        assert_eq!(transcript.gaps.len(), 1);
    }

    /// Cutting meeting chunks used to transcribe them on the spot, inside
    /// the event loop, so a dictation hotkey pressed meanwhile waited for
    /// the chunk. Now the loop hands chunks to the meeting worker and gets
    /// back to work; past two pending pairs it keeps the audio buffered.
    #[tokio::test]
    async fn meeting_chunks_do_not_hold_up_the_event_loop() {
        let dir = TempDir::new().unwrap();
        let mut config = Config::default();
        config.audio.feedback.enabled = false;
        config.state_file = None;
        config.meeting.status_notifications = "never".to_string();
        config.meeting.chunk_duration_secs = 5;
        let mut daemon = Daemon::new(config, None);

        let meeting_config = meeting::MeetingConfig {
            enabled: true,
            chunk_duration_secs: 5,
            storage: StorageConfig {
                storage_path: dir.path().to_path_buf(),
                retain_audio: false,
                max_meetings: 0,
                my_name: None,
            },
            ..Default::default()
        };
        let (release, held) = std::sync::mpsc::channel();
        let (tx, rx) = meeting::event_channel();
        let mut running = MeetingDaemon::for_test(
            meeting_config,
            Arc::new(HeldTranscriber(std::sync::Mutex::new(held))),
            None,
            tx,
        );
        running.start(Some("Call".to_string()), None).await.unwrap();
        let worker = MeetingWorker::spawn(running).map_err(|f| f.0).unwrap();
        daemon.meeting_daemon = Some(worker.clone());
        daemon.meeting_event_rx = Some(rx);

        // Three chunks of continuous speech.
        let chunk = daemon.meeting_chunk_samples();
        daemon.meeting_mic_buffer = (0..3 * chunk)
            .map(|i| 0.5 * (i as f32 * 0.17).sin())
            .collect();

        tokio::time::timeout(
            Duration::from_secs(2),
            daemon.process_buffered_meeting_audio(false),
        )
        .await
        .expect("handing chunks over must not wait for them to be transcribed");
        assert_eq!(worker.pending(), meeting::worker::MAX_PENDING_PAIRS);
        let kept = daemon.meeting_mic_buffer.len();
        assert!(kept >= chunk, "the third chunk stays buffered ({kept})");

        // The worker catches up, and the next tick hands the rest over.
        release.send(()).unwrap();
        release.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(10), worker.quiesce())
            .await
            .unwrap();
        daemon.process_buffered_meeting_audio(false).await;
        assert!(daemon.meeting_mic_buffer.len() < chunk);
        assert_eq!(worker.pending(), 1);
        release.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(10), worker.quiesce())
            .await
            .unwrap();

        // Stop transcribes the tail too before the meeting is saved.
        let tail = daemon.meeting_mic_buffer.len();
        if tail > 0 {
            release.send(()).unwrap();
        }
        tokio::time::timeout(Duration::from_secs(10), daemon.stop_meeting())
            .await
            .expect("stop finishes")
            .unwrap();
        assert!(daemon.meeting_daemon.is_none());
        let saved = meeting::get_meeting(
            &meeting::MeetingConfig {
                storage: StorageConfig {
                    storage_path: dir.path().to_path_buf(),
                    retain_audio: false,
                    max_meetings: 0,
                    my_name: None,
                },
                ..Default::default()
            },
            "latest",
        )
        .unwrap();
        let expected = 3 + usize::from(tail > 0);
        assert_eq!(saved.transcript.segments.len(), expected);
    }

    /// The event loop is the only reader of a meeting's events, and it runs
    /// the meeting's work inline, so nothing the meeting publishes may wait
    /// for a reader. Naming a speaker who had 52 lines published 52 events
    /// into a channel that held 32: the loop waited on itself, and the
    /// daemon stopped transcribing, dictating and answering `meeting stop`
    /// until it was restarted. Here the daemon applies that edit with its
    /// receiver unread, as inside the loop's trigger handler, and then
    /// takes the next command.
    #[tokio::test]
    async fn an_edit_of_many_lines_leaves_the_daemon_running() {
        const LINES: u32 = 52;
        let dir = TempDir::new().unwrap();
        let mut config = Config::default();
        config.audio.feedback.enabled = false;
        // Nothing written to the runtime directory, nothing shown.
        config.state_file = None;
        config.meeting.status_notifications = "never".to_string();
        let mut daemon = Daemon::new(config, None);

        let meeting_config = meeting::MeetingConfig {
            enabled: true,
            storage: StorageConfig {
                storage_path: dir.path().to_path_buf(),
                retain_audio: false,
                max_meetings: 0,
                my_name: None,
            },
            ..Default::default()
        };
        // The channel `start_meeting` gives a meeting.
        let (tx, mut rx) = meeting::event_channel();
        let mut running =
            MeetingDaemon::for_test(meeting_config, Arc::new(FixedTranscriber("")), None, tx);
        let id = running.start(Some("Call".to_string()), None).await.unwrap();
        assert!(matches!(rx.try_recv(), Ok(MeetingEvent::Started { .. })));
        let transcript = &mut running.current_meeting_mut().unwrap().transcript;
        for i in 0..LINES {
            let start = u64::from(i) * 5_000;
            let mut line =
                meeting::TranscriptSegment::new(i, start, start + 4_000, format!("line {i}"), i);
            line.source = meeting::AudioSource::Loopback;
            line.speaker_id = Some("Remote 2".to_string());
            transcript.add_segment(line);
        }
        // Saved as after every chunk, then what `voxtype meeting label`
        // stores before it drops its trigger.
        let saved = transcript.clone();
        running.storage().save_transcript(&id, &saved).unwrap();
        running
            .storage()
            .set_speaker_label(&id, "Remote 2", "Chris")
            .unwrap();
        daemon.meeting_daemon = Some(MeetingWorker::spawn(running).map_err(|f| f.0).unwrap());
        daemon.meeting_event_rx = Some(rx);

        let wait = Duration::from_secs(5);
        tokio::time::timeout(wait, daemon.apply_meeting_edits())
            .await
            .expect("the daemon waited on its own meeting events: it would hang here");
        tokio::time::timeout(wait, daemon.pause_meeting())
            .await
            .expect("the daemon did not get to the next command")
            .unwrap();
        assert!(daemon.meeting_daemon.as_ref().unwrap().state().is_paused());

        // Back in the loop, every changed line is there to publish.
        let rx = daemon.meeting_event_rx.as_mut().unwrap();
        let events: Vec<MeetingEvent> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        let named = events
            .iter()
            .filter(|event| {
                matches!(
                    event,
                    MeetingEvent::SegmentUpdated { segment }
                        if segment.speaker_label.as_deref() == Some("Chris")
                )
            })
            .count();
        assert_eq!(named, LINES as usize);
        assert!(matches!(events.last(), Some(MeetingEvent::Paused)));
    }

    fn parakeet_daemon(on_demand: bool) -> Daemon {
        let mut config = Config::default();
        config.audio.feedback.enabled = false;
        config.set_model_for(TranscriptionEngine::Parakeet, "parakeet-tdt-0.6b-v2");
        config.parakeet.as_mut().unwrap().on_demand_loading = on_demand;
        Daemon::new(config, None)
    }

    #[test]
    fn override_config_swaps_the_engine_and_turns_off_streaming() {
        let mut base = Config::default();
        base.set_model_for(TranscriptionEngine::Parakeet, "parakeet-tdt-0.6b-v2");
        base.parakeet.as_mut().unwrap().streaming = crate::config::ParakeetStreamingMode::Auto;
        base.whisper.streaming = true;

        let whisper = override_config(&base, TranscriptionEngine::Whisper, "base.en");
        assert_eq!(whisper.engine, TranscriptionEngine::Whisper);
        assert_eq!(whisper.whisper.model, "base.en");
        assert!(!whisper.whisper.streaming);
        assert_eq!(whisper.whisper.remote_model, None);

        let parakeet =
            override_config(&base, TranscriptionEngine::Parakeet, "parakeet-tdt-0.6b-v3");
        let section = parakeet.parakeet.unwrap();
        assert_eq!(section.model, "parakeet-tdt-0.6b-v3");
        assert!(!section.streaming.is_enabled());

        // The daemon's own config is untouched.
        assert_eq!(base.engine, TranscriptionEngine::Parakeet);
        assert!(base.whisper.streaming);
    }

    #[test]
    fn remote_whisper_override_names_the_remote_model() {
        let mut base = Config::default();
        base.set_model_for(TranscriptionEngine::Parakeet, "parakeet-tdt-0.6b-v2");
        base.whisper.mode = Some(WhisperMode::Remote);
        let config = override_config(&base, TranscriptionEngine::Whisper, "large-v3");
        assert_eq!(config.whisper.remote_model.as_deref(), Some("large-v3"));
    }

    #[tokio::test]
    async fn override_transcriber_reuses_the_cached_instance() {
        let mut daemon = parakeet_daemon(false);
        let cached: Arc<dyn Transcriber> = Arc::new(FixedTranscriber("cached"));
        daemon.override_cache = Some(("base.en".to_string(), cached.clone()));

        let got = daemon
            .override_transcriber("base.en", TranscriptionEngine::Whisper, "base.en")
            .await
            .unwrap();
        assert!(Arc::ptr_eq(&got, &cached));
        assert!(
            daemon.override_cache.is_some(),
            "kept loaded for the next override"
        );

        // Starting another recording with the same override doesn't reload.
        daemon.start_override_load("base.en", TranscriptionEngine::Whisper, "base.en", vec![]);
        assert!(daemon.override_load_task.is_none());
    }

    #[tokio::test]
    async fn a_language_override_transcribes_with_its_own_cached_transcriber() {
        let mut daemon = parakeet_daemon(false);
        let mut config = daemon.config.clone();
        config.set_model_for(TranscriptionEngine::Cohere, "cohere-transcribe-q4f16");
        config.set_engine_language("de").unwrap();
        let key = "cohere-transcribe-q4f16 (language de)".to_string();
        daemon.recording_language = Some(LanguageOverride {
            key: key.clone(),
            config,
        });
        let cached: Arc<dyn Transcriber> = Arc::new(FixedTranscriber("de"));
        daemon.override_cache = Some((key.clone(), cached.clone()));

        let got = daemon.get_transcriber_for_recording(None).await.unwrap();
        assert!(Arc::ptr_eq(&got, &cached));
        // Kept for the next recording in that language.
        assert!(matches!(&daemon.override_cache, Some((name, _)) if *name == key));
    }

    #[test]
    fn a_language_the_engine_already_writes_needs_no_second_transcriber() {
        let mut daemon = parakeet_daemon(false);
        daemon
            .config
            .set_model_for(TranscriptionEngine::Whisper, "large-v3-turbo");
        daemon.config.whisper.language = crate::config::LanguageConfig::Single("es".into());
        assert!(daemon.resolve_language_override(None, "es").is_none());
        let english = daemon.resolve_language_override(None, "en").unwrap();
        assert_eq!(english.key, "large-v3-turbo (language en)");
        assert_eq!(english.config.active_language(), Some("en"));
        // The daemon's own config is untouched.
        assert_eq!(daemon.config.active_language(), Some("es"));
        // An engine with no language setting records in the configured way.
        daemon
            .config
            .set_model_for(TranscriptionEngine::Parakeet, "parakeet-tdt-0.6b-v3");
        assert!(daemon.resolve_language_override(None, "de").is_none());
    }

    #[tokio::test]
    async fn on_demand_override_is_released_after_use() {
        let mut daemon = parakeet_daemon(true);
        let cached: Arc<dyn Transcriber> = Arc::new(FixedTranscriber("cached"));
        daemon.override_cache = Some(("base.en".to_string(), cached.clone()));

        let got = daemon
            .override_transcriber("base.en", TranscriptionEngine::Whisper, "base.en")
            .await
            .unwrap();
        assert!(Arc::ptr_eq(&got, &cached));
        assert!(daemon.override_cache.is_none());
    }

    #[tokio::test]
    async fn eager_chunks_pick_up_a_finished_override_load() {
        let mut daemon = parakeet_daemon(false);
        let task: TranscriberLoadTask = tokio::task::spawn_blocking(|| {
            Ok(Arc::new(FixedTranscriber("loaded")) as Arc<dyn Transcriber>)
        });
        while !task.is_finished() {
            tokio::task::yield_now().await;
        }
        daemon.override_load_task = Some(("base.en".to_string(), task));

        // A different override's load isn't touched.
        assert!(daemon.ready_override("small.en").await.is_none());
        assert!(daemon.override_load_task.is_some());

        let ready = daemon.ready_override("base.en").await.unwrap();
        assert_eq!(ready.transcribe(&[]).unwrap(), "loaded");
        assert!(daemon.override_load_task.is_none());
        assert!(matches!(&daemon.override_cache, Some((name, _)) if name == "base.en"));
    }

    /// #643: the panic-recovery arm in handle_transcription_result must fire
    /// only for a real panic. Both JoinError flavors are constructed for real
    /// here — a task that panics and a task that gets aborted — because the
    /// two are indistinguishable by type and only differ in what
    /// `is_cancelled`/`is_panic` report.
    #[tokio::test]
    async fn join_error_distinguishes_panic_from_abort() {
        // Keep the spawned panic from printing a backtrace into test output.
        let prev_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let panic_err = tokio::spawn(async { panic!("engine blew up") })
            .await
            .expect_err("a panicking task must yield a JoinError");
        std::panic::set_hook(prev_hook);
        assert!(panic_err.is_panic());
        assert!(join_error_poisons_engine(&panic_err));

        let aborted = tokio::spawn(async {
            tokio::time::sleep(Duration::from_secs(3600)).await;
        });
        aborted.abort();
        let abort_err = aborted
            .await
            .expect_err("an aborted task must yield a JoinError");
        assert!(abort_err.is_cancelled());
        assert!(!join_error_poisons_engine(&abort_err));
    }

    // Helper to create a test runtime directory and set it up
    fn with_test_runtime_dir<F, R>(f: F) -> R
    where
        F: FnOnce(&std::path::Path) -> R,
    {
        let temp_dir = TempDir::new().unwrap();
        let runtime_dir = temp_dir.path();

        // We can't easily mock Config::runtime_dir(), so we test the file operations
        // directly using the same logic as the functions under test
        f(runtime_dir)
    }

    #[test]
    fn discarding_a_recording_clears_every_override_it_can_carry() {
        // The cancel paths used to clear four of these and leave
        // auto_submit/shift_enter behind for the next recording.
        let dir = TempDir::new().unwrap();
        for name in RECORDING_OVERRIDE_FILES {
            fs::write(dir.path().join(name), "x").unwrap();
        }
        fs::write(dir.path().join("unrelated"), "keep").unwrap();
        discard_recording_overrides_in(dir.path());
        for name in RECORDING_OVERRIDE_FILES {
            assert!(!dir.path().join(name).exists(), "{name} survived");
        }
        assert!(dir.path().join("unrelated").exists());
    }

    #[test]
    fn a_new_daemon_drops_a_killed_daemons_recording_files() {
        // #853: `record start --file=... --no-auto-submit
        // --no-smart-auto-submit`, then SIGKILL mid-recording. The next
        // daemon must not send its first hotkey recording to that file.
        let dir = TempDir::new().unwrap();
        let runtime = dir.path();
        fs::write(runtime.join("output_mode_override"), "file:/tmp/out.txt").unwrap();
        fs::write(runtime.join("auto_submit_override"), "false").unwrap();
        fs::write(runtime.join("smart_auto_submit_override"), "false").unwrap();
        fs::write(runtime.join("shift_enter_override"), "true").unwrap();
        fs::write(runtime.join("model_override"), "large-v3").unwrap();
        fs::write(runtime.join("profile_override"), "slack").unwrap();
        fs::write(runtime.join("no_osd_override"), "true").unwrap();
        fs::write(runtime.join("no_feedback_override"), "true").unwrap();
        fs::write(runtime.join("cancel"), "1").unwrap();
        fs::write(runtime.join(START_REQUEST_FILE), "1").unwrap();
        let state_file = runtime.join("state");
        fs::write(&state_file, "recording").unwrap();
        // Held or owned by the starting daemon, or not ours at all.
        fs::write(runtime.join("voxtype.lock"), "4242").unwrap();
        fs::write(runtime.join("pid"), "4141").unwrap();
        fs::write(runtime.join("unrelated"), "keep").unwrap();

        clear_previous_daemon_files(runtime, Some(&state_file));

        for name in RECORDING_OVERRIDE_FILES.iter().copied().chain([
            "no_osd_override",
            "no_feedback_override",
            "cancel",
            START_REQUEST_FILE,
            "state",
        ]) {
            assert!(!runtime.join(name).exists(), "{name} survived a restart");
        }
        for name in ["voxtype.lock", "pid", "unrelated"] {
            assert!(runtime.join(name).exists(), "{name} was removed");
        }
    }

    #[test]
    fn a_new_daemon_without_a_state_file_still_drops_overrides() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("output_mode_override"), "clipboard").unwrap();
        fs::write(dir.path().join("state"), "recording").unwrap();

        clear_previous_daemon_files(dir.path(), None);

        assert!(!dir.path().join("output_mode_override").exists());
        // state_file disabled in config: the file is not this daemon's.
        assert!(dir.path().join("state").exists());
    }

    #[test]
    fn override_file_list_matches_the_readers() {
        // Every per-recording override the daemon reads must be discarded.
        for name in [
            "output_mode",
            "model",
            "profile",
            "auto_submit",
            "shift_enter",
            "smart_auto_submit",
        ] {
            assert!(
                RECORDING_OVERRIDE_FILES.contains(&format!("{name}_override").as_str()),
                "{name}"
            );
        }
    }

    #[test]
    fn an_empty_transcript_leaves_no_newline_behind() {
        let dir = TempDir::new().unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();

        // Overwrite still replaces the previous transcript, with nothing.
        let overwrite = dir.path().join("overwrite.txt");
        fs::write(&overwrite, "previous transcript\n").unwrap();
        runtime
            .block_on(write_transcription_to_file(
                &overwrite,
                "",
                &FileMode::Overwrite,
            ))
            .unwrap();
        assert_eq!(fs::read_to_string(&overwrite).unwrap(), "");

        // Append adds nothing and doesn't create a missing file.
        let append = dir.path().join("append.txt");
        fs::write(&append, "first\n").unwrap();
        runtime
            .block_on(write_transcription_to_file(&append, "", &FileMode::Append))
            .unwrap();
        assert_eq!(fs::read_to_string(&append).unwrap(), "first\n");
        let missing = dir.path().join("missing.txt");
        runtime
            .block_on(write_transcription_to_file(&missing, "", &FileMode::Append))
            .unwrap();
        assert!(!missing.exists());

        // Non-empty text keeps its trailing newline.
        runtime
            .block_on(write_transcription_to_file(
                &append,
                "second",
                &FileMode::Append,
            ))
            .unwrap();
        assert_eq!(fs::read_to_string(&append).unwrap(), "first\nsecond\n");
    }

    #[test]
    fn overwrite_is_atomic_from_a_readers_point_of_view() {
        // A reader that polls for a non-empty transcript must never observe a
        // partial one, so the staged file must not be the target path and the
        // target must appear complete in one step.
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("dictation.txt");
        let staged = temp_sibling(&target);
        assert_ne!(staged, target);
        assert_eq!(staged.parent(), target.parent());

        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime
            .block_on(write_transcription_to_file(
                &target,
                "the quick brown fox",
                &FileMode::Overwrite,
            ))
            .unwrap();

        assert_eq!(
            fs::read_to_string(&target).unwrap().trim_end(),
            "the quick brown fox"
        );
        assert!(!staged.exists(), "staging file must not survive the write");
    }

    #[test]
    fn clipboard_redirects_get_their_own_outcome() {
        use osd::session::OutcomeKind;
        assert_eq!(copied_outcome(output::Delivery::Delivered), None);
        assert_eq!(
            copied_outcome(output::Delivery::CopiedNoTextField).map(|(k, _)| k),
            Some(OutcomeKind::CopiedNoTextField)
        );
        assert_eq!(
            copied_outcome(output::Delivery::CopiedPasswordField).map(|(k, _)| k),
            Some(OutcomeKind::CopiedPasswordField)
        );
        assert_eq!(
            copied_outcome(output::Delivery::CopiedWindowChanged).map(|(k, _)| k),
            Some(OutcomeKind::CopiedWindowChanged)
        );
    }

    #[test]
    fn only_the_quickshell_osd_shows_copied_outcomes() {
        use osd::config::{OsdConfig, OsdFrontend};
        let quickshell = OsdConfig {
            enabled: true,
            frontend: OsdFrontend::Quickshell,
            ..Default::default()
        };
        assert!(osd_shows_copied_outcome(&quickshell, true, false));
        assert!(!osd_shows_copied_outcome(&quickshell, false, false));
        assert!(!osd_shows_copied_outcome(&quickshell, true, true));
        let disabled = OsdConfig {
            enabled: false,
            ..quickshell.clone()
        };
        assert!(!osd_shows_copied_outcome(&disabled, true, false));
        for frontend in [OsdFrontend::Gtk4, OsdFrontend::Native] {
            let other = OsdConfig {
                frontend,
                ..quickshell.clone()
            };
            assert!(
                !osd_shows_copied_outcome(&other, true, false),
                "{frontend:?}"
            );
        }
        assert!(!osd_shows_copied_outcome(
            &OsdConfig::default(),
            true,
            false
        ));
    }

    #[test]
    fn overwrite_replaces_previous_transcript() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("dictation.txt");
        let runtime = tokio::runtime::Runtime::new().unwrap();
        for text in ["first pass", "second"] {
            runtime
                .block_on(write_transcription_to_file(
                    &target,
                    text,
                    &FileMode::Overwrite,
                ))
                .unwrap();
        }
        assert_eq!(fs::read_to_string(&target).unwrap().trim_end(), "second");
    }

    #[test]
    fn sidecar_sits_beside_the_transcript() {
        assert_eq!(
            result_sidecar_path(std::path::Path::new("/run/user/1000/x/dictation.txt")),
            std::path::PathBuf::from("/run/user/1000/x/dictation.txt.done")
        );
    }

    #[test]
    fn sidecar_reports_a_terminal_outcome() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("dictation.txt");

        write_result_sidecar(&target, &TranscriptOutcome::ok(19));
        let body = fs::read_to_string(result_sidecar_path(&target)).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(body.trim()).unwrap();
        assert_eq!(parsed["status"], "ok");
        assert_eq!(parsed["chars"], 19);
        assert!(parsed.get("message").is_none(), "ok carries no message");

        write_result_sidecar(&target, &TranscriptOutcome::empty());
        let body = fs::read_to_string(result_sidecar_path(&target)).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(body.trim()).unwrap();
        assert_eq!(parsed["status"], "empty");
        assert_eq!(parsed["chars"], 0);

        write_result_sidecar(&target, &TranscriptOutcome::error("disk went away"));
        let body = fs::read_to_string(result_sidecar_path(&target)).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(body.trim()).unwrap();
        assert_eq!(parsed["status"], "error");
        assert_eq!(parsed["message"], "disk went away");
    }

    #[tokio::test]
    async fn end_streaming_file_output_writes_ok_sidecar() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("streamed.txt");
        let mut config = Config::default();
        config.output.mode = OutputMode::File;
        config.output.file_path = Some(target.clone());
        config.output.fallback_to_clipboard = false;
        config.output.notification.on_transcription = false;
        config.state_file = None;
        let mut daemon = Daemon::new(config, None);

        let mut state = State::Streaming {
            started_at: Instant::now(),
            model_override: None,
            partial_buffer: String::new(),
            finalized_text: String::new(),
            typed_chars: 0,
            file_output_path: Some(target.clone()),
        };
        let mut session = StreamingSession::new(0);
        session.commit_segment_silent("hello streamed world");

        daemon
            .end_streaming(
                &mut state,
                &mut None,
                &mut None,
                &mut Some(session),
                &mut None,
                StreamingEndReason::Completed,
            )
            .await;

        assert!(state.is_idle());
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            "hello streamed world\n"
        );
        let sidecar = fs::read_to_string(result_sidecar_path(&target)).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(sidecar.trim()).unwrap();
        assert_eq!(parsed["status"], "ok");
        assert_eq!(parsed["chars"], "hello streamed world".chars().count());
        assert!(parsed.get("message").is_none());
    }

    #[tokio::test]
    async fn end_streaming_file_output_empty_writes_empty_sidecar_without_file() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("empty.txt");
        let mut config = Config::default();
        config.output.mode = OutputMode::File;
        config.output.file_path = Some(target.clone());
        config.output.fallback_to_clipboard = false;
        config.output.notification.on_transcription = false;
        config.state_file = None;
        let mut daemon = Daemon::new(config, None);

        let mut state = State::Streaming {
            started_at: Instant::now(),
            model_override: None,
            partial_buffer: String::new(),
            finalized_text: String::new(),
            typed_chars: 0,
            file_output_path: Some(target.clone()),
        };
        let session = StreamingSession::new(0);

        daemon
            .end_streaming(
                &mut state,
                &mut None,
                &mut None,
                &mut Some(session),
                &mut None,
                StreamingEndReason::Completed,
            )
            .await;

        assert!(state.is_idle());
        assert!(
            !target.exists(),
            "empty stream must not write a transcript file"
        );
        let sidecar = fs::read_to_string(result_sidecar_path(&target)).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(sidecar.trim()).unwrap();
        assert_eq!(parsed["status"], "empty");
        assert_eq!(parsed["chars"], 0);
    }

    #[tokio::test]
    async fn end_streaming_file_output_failed_empty_writes_error_sidecar() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("failed.txt");
        let mut config = Config::default();
        config.output.mode = OutputMode::File;
        config.output.file_path = Some(target.clone());
        config.output.fallback_to_clipboard = false;
        config.output.notification.on_transcription = false;
        config.state_file = None;
        let mut daemon = Daemon::new(config, None);

        let mut state = State::Streaming {
            started_at: Instant::now(),
            model_override: None,
            partial_buffer: String::new(),
            finalized_text: String::new(),
            typed_chars: 0,
            file_output_path: Some(target.clone()),
        };
        let session = StreamingSession::new(0);

        daemon
            .end_streaming(
                &mut state,
                &mut None,
                &mut None,
                &mut Some(session),
                &mut None,
                StreamingEndReason::Failed(Some("stream dropped".to_string())),
            )
            .await;

        assert!(state.is_idle());
        assert!(!target.exists());
        let sidecar = fs::read_to_string(result_sidecar_path(&target)).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(sidecar.trim()).unwrap();
        assert_eq!(parsed["status"], "error");
        assert_eq!(parsed["chars"], 0);
        assert_eq!(parsed["message"], "stream dropped");
    }

    #[tokio::test]
    async fn end_streaming_file_output_write_error_writes_error_sidecar() {
        let dir = TempDir::new().unwrap();
        // Pointing at an existing directory forces a write error while keeping
        // the sibling `<target>.done` path writable.
        let target = dir.path().join("unwritable_dir");
        fs::create_dir(&target).unwrap();
        let mut config = Config::default();
        config.output.mode = OutputMode::File;
        config.output.file_path = Some(target.clone());
        config.output.fallback_to_clipboard = false;
        config.output.notification.on_transcription = false;
        config.state_file = None;
        let mut daemon = Daemon::new(config, None);

        let mut state = State::Streaming {
            started_at: Instant::now(),
            model_override: None,
            partial_buffer: String::new(),
            finalized_text: String::new(),
            typed_chars: 0,
            file_output_path: Some(target.clone()),
        };
        let mut session = StreamingSession::new(0);
        session.commit_segment_silent("will fail to write");

        daemon
            .end_streaming(
                &mut state,
                &mut None,
                &mut None,
                &mut Some(session),
                &mut None,
                StreamingEndReason::Completed,
            )
            .await;

        assert!(state.is_idle());
        let sidecar = fs::read_to_string(result_sidecar_path(&target)).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(sidecar.trim()).unwrap();
        assert_eq!(parsed["status"], "error");
        assert_eq!(parsed["chars"], 0);
        assert!(
            parsed["message"].as_str().is_some_and(|m| !m.is_empty()),
            "error sidecar must carry a diagnostic message"
        );
    }

    #[test]
    fn test_validate_diarization_override_accepts_allowlist() {
        assert_eq!(
            validate_diarization_override("simple".to_string()),
            Some("simple".to_string())
        );
        assert_eq!(
            validate_diarization_override("ml".to_string()),
            Some("ml".to_string())
        );
    }

    #[test]
    fn test_validate_diarization_override_rejects_unknown() {
        // Random unknown value the daemon should never propagate.
        assert_eq!(validate_diarization_override("bogus".to_string()), None);

        // Path-traversal flavor — `ALLOWED_DIARIZATION_OVERRIDES` is an exact
        // string match so traversal can't sneak through, but the test pins
        // the contract.
        assert_eq!(
            validate_diarization_override("../../etc/passwd".to_string()),
            None
        );

        // Empty string (already filtered by `read_trimmed_nonempty` before
        // this function is reached, but defense-in-depth).
        assert_eq!(validate_diarization_override(String::new()), None);

        // Common case variations that look like the right thing but aren't:
        // case-sensitive match prevents these.
        assert_eq!(validate_diarization_override("ML".to_string()), None);
        assert_eq!(validate_diarization_override("Simple".to_string()), None);

        // Whitespace-padded values shouldn't slip through if the trim step
        // upstream somehow didn't fire.
        assert_eq!(validate_diarization_override(" ml".to_string()), None);
        assert_eq!(validate_diarization_override("ml ".to_string()), None);
    }

    #[test]
    fn test_validate_diarization_override_const_in_sync() {
        // Pin the allowlist contents so a future expansion of the CLI's
        // `value_parser` requires touching this test, keeping the daemon
        // and CLI surfaces in sync.
        assert_eq!(ALLOWED_DIARIZATION_OVERRIDES, &["simple", "ml", "hybrid"]);
    }

    /// #636: the OSD suppression marker is created and removed, never
    /// rewritten, because both OSD frontends treat "file exists" as the
    /// signal. Absent is the overwhelmingly common case and must be cheap.
    #[test]
    fn test_osd_suppression_marker_lifecycle() {
        with_test_runtime_dir(|dir| {
            let marker = dir.join("osd_suppressed");
            assert!(!marker.exists(), "marker must start absent");

            set_osd_suppressed_at(&marker, true);
            assert!(marker.exists(), "marker not written");

            // Idempotent: setting it twice is not an error and leaves one file.
            set_osd_suppressed_at(&marker, true);
            assert!(marker.exists());

            set_osd_suppressed_at(&marker, false);
            assert!(!marker.exists(), "marker not cleared");

            // Clearing an already-absent marker must not panic or error.
            set_osd_suppressed_at(&marker, false);
            assert!(!marker.exists());
        });
    }

    #[test]
    fn cancel_issued_after_a_start_request_targets_it() {
        // `record start; record cancel` back to back.
        assert!(cancel_targets_start(Some(100), Some(150)));
        assert!(cancel_targets_start(Some(100), Some(100)));
    }

    #[test]
    fn leftover_cancels_never_target_a_start() {
        // An idle `record cancel`, then a start: #606's stale trigger.
        assert!(!cancel_targets_start(Some(200), Some(150)));
        // Hotkey starts carry no request.
        assert!(!cancel_targets_start(None, Some(150)));
        // Cancels from an older CLI carry no stamp.
        assert!(!cancel_targets_start(Some(100), None));
        assert!(!cancel_targets_start(None, None));
    }

    #[test]
    fn trigger_stamps_round_trip_and_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cancel");
        let first = trigger_stamp();
        std::fs::write(&path, &first).unwrap();
        assert_eq!(read_trigger_stamp(&path), first.parse().ok());
        assert!(trigger_stamp().parse::<u128>().unwrap() >= first.parse::<u128>().unwrap());

        std::fs::write(&path, "cancel").unwrap();
        assert_eq!(read_trigger_stamp(&path), None);
        assert_eq!(read_trigger_stamp(&dir.path().join("missing")), None);
    }

    #[test]
    fn test_cancel_file_detection() {
        with_test_runtime_dir(|dir| {
            let cancel_file = dir.join("cancel");

            // File doesn't exist - should return false
            assert!(!cancel_file.exists());

            // Create the cancel file
            fs::write(&cancel_file, "").unwrap();
            assert!(cancel_file.exists());

            // After checking, file should be removed (simulating check_cancel_requested behavior)
            if cancel_file.exists() {
                let _ = fs::remove_file(&cancel_file);
            }
            assert!(!cancel_file.exists());
        });
    }

    #[test]
    fn test_cancel_file_cleanup() {
        with_test_runtime_dir(|dir| {
            let cancel_file = dir.join("cancel");

            // Create a stale cancel file
            fs::write(&cancel_file, "").unwrap();
            assert!(cancel_file.exists());

            // Cleanup should remove it (simulating cleanup_cancel_file behavior)
            if cancel_file.exists() {
                let _ = fs::remove_file(&cancel_file);
            }
            assert!(!cancel_file.exists());

            // Cleanup on non-existent file should not error
            if cancel_file.exists() {
                let _ = fs::remove_file(&cancel_file);
            }
            // Should not panic
        });
    }

    #[test]
    fn file_override_with_a_path_sets_file_mode_and_path() {
        let resolved = apply_output_override(
            &crate::config::OutputConfig::default(),
            Some(OutputOverride::FileWithPath(PathBuf::from("/tmp/out.txt"))),
        );

        assert_eq!(resolved.mode, OutputMode::File);
        assert_eq!(resolved.file_path, Some(PathBuf::from("/tmp/out.txt")));
    }

    #[test]
    fn bare_file_override_keeps_the_configured_path() {
        let base = crate::config::OutputConfig {
            file_path: Some(PathBuf::from("/tmp/configured.txt")),
            ..crate::config::OutputConfig::default()
        };

        let resolved = apply_output_override(&base, Some(OutputOverride::Mode(OutputMode::File)));

        assert_eq!(resolved.mode, OutputMode::File);
        assert_eq!(
            resolved.file_path,
            Some(PathBuf::from("/tmp/configured.txt"))
        );
    }

    #[test]
    fn mode_overrides_replace_only_the_mode() {
        let base = crate::config::OutputConfig {
            mode: OutputMode::File,
            append_text: Some("!".to_string()),
            ..crate::config::OutputConfig::default()
        };

        for mode in [OutputMode::Type, OutputMode::Clipboard, OutputMode::Paste] {
            let resolved = apply_output_override(&base, Some(OutputOverride::Mode(mode.clone())));

            assert_eq!(resolved.mode, mode);
            assert_eq!(resolved.append_text, Some("!".to_string()));
        }
    }

    #[test]
    fn absent_override_preserves_the_mode() {
        let base = crate::config::OutputConfig {
            mode: OutputMode::Paste,
            ..crate::config::OutputConfig::default()
        };

        let resolved = apply_output_override(&base, None);

        assert_eq!(resolved.mode, OutputMode::Paste);
    }

    #[test]
    fn test_output_mode_override_type() {
        with_test_runtime_dir(|dir| {
            let override_file = dir.join("output_mode_override");

            fs::write(&override_file, "type").unwrap();
            let content = fs::read_to_string(&override_file).unwrap();
            assert_eq!(content.trim(), "type");
        });
    }

    #[test]
    fn test_output_mode_override_clipboard() {
        with_test_runtime_dir(|dir| {
            let override_file = dir.join("output_mode_override");

            fs::write(&override_file, "clipboard").unwrap();
            let content = fs::read_to_string(&override_file).unwrap();
            assert_eq!(content.trim(), "clipboard");
        });
    }

    #[test]
    fn test_output_mode_override_paste() {
        with_test_runtime_dir(|dir| {
            let override_file = dir.join("output_mode_override");

            fs::write(&override_file, "paste").unwrap();
            let content = fs::read_to_string(&override_file).unwrap();
            assert_eq!(content.trim(), "paste");
        });
    }

    #[test]
    fn test_output_mode_override_invalid_returns_none_equivalent() {
        with_test_runtime_dir(|dir| {
            let override_file = dir.join("output_mode_override");

            fs::write(&override_file, "invalid_mode").unwrap();
            let content = fs::read_to_string(&override_file).unwrap();

            // Simulating the match logic from read_output_mode_override
            let result = match content.trim() {
                "type" => Some(OutputMode::Type),
                "clipboard" => Some(OutputMode::Clipboard),
                "paste" => Some(OutputMode::Paste),
                _ => None,
            };
            assert!(result.is_none());
        });
    }

    #[test]
    fn test_output_mode_override_file_with_path() {
        with_test_runtime_dir(|dir| {
            let override_file = dir.join("output_mode_override");

            // Test "file:/path/to/file.txt" format
            fs::write(&override_file, "file:/tmp/output.txt").unwrap();
            let content = fs::read_to_string(&override_file).unwrap();
            let trimmed = content.trim();

            assert!(trimmed.starts_with("file:"));
            let path = trimmed.strip_prefix("file:").unwrap();
            assert_eq!(path, "/tmp/output.txt");
        });
    }

    #[test]
    fn test_output_mode_override_file_consumed_after_read() {
        with_test_runtime_dir(|dir| {
            let override_file = dir.join("output_mode_override");

            fs::write(&override_file, "type").unwrap();
            assert!(override_file.exists());

            // Read and consume (simulating read_output_mode_override behavior)
            let _ = fs::read_to_string(&override_file).unwrap();
            let _ = fs::remove_file(&override_file);

            assert!(!override_file.exists());
        });
    }

    #[test]
    fn test_output_mode_override_whitespace_trimmed() {
        with_test_runtime_dir(|dir| {
            let override_file = dir.join("output_mode_override");

            fs::write(&override_file, "  clipboard  \n").unwrap();
            let content = fs::read_to_string(&override_file).unwrap();

            let result = match content.trim() {
                "type" => Some(OutputMode::Type),
                "clipboard" => Some(OutputMode::Clipboard),
                "paste" => Some(OutputMode::Paste),
                "file" => Some(OutputMode::File),
                _ => None,
            };
            assert_eq!(result, Some(OutputMode::Clipboard));
        });
    }

    #[test]
    fn test_cleanup_output_mode_override() {
        with_test_runtime_dir(|dir| {
            let override_file = dir.join("output_mode_override");

            // Create the file
            fs::write(&override_file, "type").unwrap();
            assert!(override_file.exists());

            // Cleanup (simulating cleanup_output_mode_override behavior)
            let _ = fs::remove_file(&override_file);
            assert!(!override_file.exists());

            // Cleanup on non-existent file should not error
            let _ = fs::remove_file(&override_file);
            // Should not panic
        });
    }

    #[test]
    fn test_instance_lock_acquisition_succeeds() {
        with_test_runtime_dir(|dir| {
            let lock_path = dir.join("voxtype.lock");
            let lock = InstanceLock::acquire(&lock_path);

            assert!(lock.is_ok(), "Lock acquisition should succeed");
            assert!(lock_path.exists(), "Lock file should be created");
        });
    }

    #[test]
    fn test_instance_lock_blocks_second_instance() {
        with_test_runtime_dir(|dir| {
            let lock_path = dir.join("voxtype.lock");

            // First lock acquisition
            let _lock1 = InstanceLock::acquire(&lock_path).expect("First lock should succeed");

            // Second lock acquisition should fail
            let result = InstanceLock::acquire(&lock_path);

            assert!(result.is_err(), "Second lock acquisition should fail");
        });
    }

    #[test]
    fn test_instance_lock_released_on_drop() {
        with_test_runtime_dir(|dir| {
            let lock_path = dir.join("voxtype.lock");

            // Acquire and drop lock in inner scope
            {
                let _lock = InstanceLock::acquire(&lock_path).expect("Lock should succeed");
            }

            // New lock acquisition should succeed after previous lock was dropped
            let result = InstanceLock::acquire(&lock_path);

            assert!(
                result.is_ok(),
                "Lock acquisition should succeed after previous lock dropped: {:?}",
                result.err()
            );
        });
    }

    #[test]
    fn test_stale_lockfile_cleanup() {
        with_test_runtime_dir(|dir| {
            let lock_path = dir.join("voxtype.lock");

            // Write a stale lockfile with a PID that doesn't exist
            // PID 99999999 is very unlikely to exist
            std::fs::write(&lock_path, "99999999").expect("Failed to write stale lockfile");
            assert!(lock_path.exists(), "Stale lockfile should exist");

            // cleanup_stale_lockfile should detect and remove it
            let cleaned = cleanup_stale_lockfile(&lock_path);
            assert!(cleaned, "Stale lockfile should be cleaned up");
            assert!(!lock_path.exists(), "Stale lockfile should be removed");
        });
    }

    #[test]
    fn test_stale_lockfile_not_cleaned_if_pid_running() {
        with_test_runtime_dir(|dir| {
            let lock_path = dir.join("voxtype.lock");

            // Write a lockfile with our own PID (which is running)
            let our_pid = std::process::id();
            std::fs::write(&lock_path, our_pid.to_string()).expect("Failed to write lockfile");

            // cleanup_stale_lockfile should NOT remove it (PID is running)
            let cleaned = cleanup_stale_lockfile(&lock_path);
            assert!(!cleaned, "Lockfile with running PID should not be cleaned");
            assert!(lock_path.exists(), "Lockfile should still exist");
        });
    }

    #[test]
    fn an_idle_stop_is_announced_once_where_notifications_would_stack() {
        let shown = |replaces| {
            let mut announced = u64::MAX;
            let seconds = [10, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0];
            Vec::from_iter(seconds.into_iter().filter(|left| {
                let due = idle_notice_due(*left, announced, replaces);
                if due {
                    announced = *left;
                }
                due
            }))
        };
        assert_eq!(shown(true), [10, 9, 8, 7, 6, 5, 4, 3, 2, 1]);
        assert_eq!(shown(false), [10]);
    }

    #[test]
    fn cap_warning_comes_once_the_lead_is_reached() {
        let secs = Duration::from_secs;
        // 600s cap: warn from 30s left.
        assert_eq!(cap_warning_due(secs(500), secs(600)), None);
        assert_eq!(cap_warning_due(secs(570), secs(600)), Some(secs(30)));
        assert_eq!(cap_warning_due(secs(590), secs(600)), Some(secs(10)));
        assert_eq!(cap_warning_due(secs(700), secs(600)), Some(secs(0)));
        // Default 60s cap: warn from 10s left.
        assert_eq!(cap_warning_due(secs(45), secs(60)), None);
        assert_eq!(cap_warning_due(secs(50), secs(60)), Some(secs(10)));
        // Very short caps never warn.
        assert_eq!(cap_warning_due(secs(15), secs(20)), None);
    }

    #[test]
    fn instance_lock_creates_a_missing_runtime_dir() {
        with_test_runtime_dir(|dir| {
            let runtime = dir.join("voxtype");
            let _lock = acquire_instance_lock(&runtime).expect("lock should succeed");
            assert!(runtime.join("voxtype.lock").exists());
        });
    }

    #[test]
    fn instance_lock_refuses_a_live_holder_and_leaves_its_lockfile() {
        with_test_runtime_dir(|dir| {
            let lock_path = dir.join("voxtype.lock");
            let live = std::process::id().to_string();
            std::fs::write(&lock_path, &live).unwrap();

            assert!(acquire_instance_lock(dir).is_err());
            assert_eq!(std::fs::read_to_string(&lock_path).unwrap(), live);
        });
    }

    #[test]
    fn instance_lock_recovers_a_stale_lockfile() {
        with_test_runtime_dir(|dir| {
            std::fs::write(dir.join("voxtype.lock"), "99999999").unwrap();
            let _lock = acquire_instance_lock(dir).expect("stale lock should recover");
            let holder = std::fs::read_to_string(dir.join("voxtype.lock")).unwrap();
            assert_eq!(holder.trim(), std::process::id().to_string());
        });
    }
    #[derive(Clone, Copy)]
    enum FakeStreamingMode {
        Error,
        NeverEndsAfterStop,
    }

    struct FakeStreamingTranscriber {
        mode: FakeStreamingMode,
        recovered_text: &'static str,
        batch_calls: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Transcriber for FakeStreamingTranscriber {
        fn transcribe(&self, samples: &[f32]) -> TranscriptionResult {
            assert_eq!(samples, recovery_samples().as_slice());
            self.batch_calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(self.recovered_text.to_string())
        }

        fn as_streaming(&self) -> Option<&dyn crate::transcribe::StreamingTranscriber> {
            Some(self)
        }
    }

    impl crate::transcribe::StreamingTranscriber for FakeStreamingTranscriber {
        fn start_stream(
            &self,
            mut samples_rx: tokio::sync::mpsc::Receiver<Vec<f32>>,
        ) -> std::result::Result<StreamHandle, crate::error::TranscribeError> {
            let (events_tx, events_rx) = tokio::sync::mpsc::channel(1);
            let (cancel, cancel_rx) = tokio::sync::oneshot::channel();
            let task = match self.mode {
                FakeStreamingMode::Error => tokio::spawn(async move {
                    let _ = events_tx
                        .send(StreamingEvent::Error(
                            crate::error::TranscribeError::InferenceFailed(
                                "planned failure".into(),
                            ),
                        ))
                        .await;
                    Ok(())
                }),
                FakeStreamingMode::NeverEndsAfterStop => tokio::spawn(async move {
                    while samples_rx.recv().await.is_some() {}
                    let _ = cancel_rx.await;
                    std::future::pending::<std::result::Result<(), crate::error::TranscribeError>>()
                        .await
                }),
            };
            Ok(StreamHandle {
                events: events_rx,
                cancel,
                task,
            })
        }
    }

    struct FakeCapture(Option<Vec<f32>>);

    #[async_trait::async_trait]
    impl AudioCapture for FakeCapture {
        async fn start(
            &mut self,
        ) -> std::result::Result<tokio::sync::mpsc::Receiver<Vec<f32>>, crate::error::AudioError>
        {
            let (_tx, rx) = tokio::sync::mpsc::channel(1);
            Ok(rx)
        }

        async fn stop(&mut self) -> std::result::Result<Vec<f32>, crate::error::AudioError> {
            Ok(self.0.take().unwrap_or_default())
        }

        async fn get_samples(&mut self) -> Vec<f32> {
            Vec::new()
        }
    }

    /// 0.3 s of a 440 Hz tone at -12 dBFS: sound the energy detector counts
    /// as speech once the mean is removed, as recovery after an empty
    /// result requires.
    fn recovery_samples() -> Vec<f32> {
        (0..4_800)
            .map(|i| 0.25 * (i as f32 * std::f32::consts::TAU * 440.0 / 16_000.0).sin())
            .collect()
    }

    fn recovery_test_daemon(transcriber: Arc<dyn Transcriber>, output_path: &Path) -> Daemon {
        let config = Config {
            engine: TranscriptionEngine::Soniox,
            // Recovery prefers the configured [whisper] backend over the
            // streaming engine that failed. Point it at a model that does
            // not exist, so building it fails on every machine and the test
            // exercises the documented last resort: the running engine's
            // own batch path, which is the injected fake here.
            whisper: crate::config::WhisperConfig {
                model: "/nonexistent/recovery-model.bin".to_string(),
                ..Default::default()
            },
            audio: crate::config::AudioConfig {
                feedback: crate::config::AudioFeedbackConfig {
                    enabled: false,
                    ..Default::default()
                },
                ..Default::default()
            },
            vad: crate::config::VadConfig {
                enabled: false,
                ..Default::default()
            },
            state_file: None,
            output: crate::config::OutputConfig {
                mode: OutputMode::File,
                file_path: Some(output_path.with_file_name("configured-output.txt")),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut daemon = Daemon::new(config, None);
        daemon.transcriber_preloaded = Some(transcriber);
        daemon
    }

    async fn assert_streaming_recovery_output(
        daemon: &mut Daemon,
        state: &mut State,
        output_path: &Path,
    ) {
        let task = daemon
            .transcription_task
            .take()
            .expect("streaming recovery must start normal batch transcription");
        daemon.handle_transcription_result(state, task.await).await;
        assert!(state.is_idle());
        assert_eq!(
            fs::read_to_string(output_path).unwrap(),
            "recovered dictation\n"
        );
        assert!(!output_path.with_file_name("configured-output.txt").exists());
    }

    #[tokio::test]
    async fn streaming_backend_error_recovers_capture_with_batch_transcription() {
        let dir = TempDir::new().unwrap();
        let output = dir.path().join("recovered.txt");
        let batch_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let fake = Arc::new(FakeStreamingTranscriber {
            mode: FakeStreamingMode::Error,
            recovered_text: "recovered dictation",
            batch_calls: batch_calls.clone(),
        });
        let mut daemon = recovery_test_daemon(fake.clone(), &output);
        let (_samples_tx, samples_rx) = tokio::sync::mpsc::channel(1);
        let mut streaming_handle = Some(fake.start_stream(samples_rx).unwrap());
        assert!(matches!(
            streaming_handle.as_mut().unwrap().events.recv().await,
            Some(StreamingEvent::Error(_))
        ));
        let mut state = State::Streaming {
            started_at: Instant::now(),
            model_override: None,
            partial_buffer: String::new(),
            finalized_text: String::new(),
            typed_chars: 0,
            file_output_path: Some(output.clone()),
        };
        let mut capture: Option<Box<dyn AudioCapture>> =
            Some(Box::new(FakeCapture(Some(recovery_samples()))));
        let mut streaming_session = Some(StreamingSession::new(0));
        let mut streaming_chain = Some(Vec::new());

        daemon
            .end_streaming(
                &mut state,
                &mut capture,
                &mut streaming_handle,
                &mut streaming_session,
                &mut streaming_chain,
                StreamingEndReason::Failed(Some("planned failure".into())),
            )
            .await;

        assert_streaming_recovery_output(&mut daemon, &mut state, &output).await;
        assert_eq!(batch_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn empty_completed_stream_recovers_the_recording() {
        let dir = TempDir::new().unwrap();
        let output = dir.path().join("recovered.txt");
        let batch_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let fake = Arc::new(FakeStreamingTranscriber {
            mode: FakeStreamingMode::Error,
            recovered_text: "recovered dictation",
            batch_calls: batch_calls.clone(),
        });
        let mut daemon = recovery_test_daemon(fake, &output);
        let mut state = State::Streaming {
            started_at: Instant::now(),
            model_override: None,
            partial_buffer: String::new(),
            finalized_text: String::new(),
            typed_chars: 0,
            file_output_path: Some(output.clone()),
        };
        let mut capture: Option<Box<dyn AudioCapture>> =
            Some(Box::new(FakeCapture(Some(recovery_samples()))));
        let mut session = Some(StreamingSession::new(0));
        let mut chain = Some(Vec::new());

        daemon
            .end_streaming(
                &mut state,
                &mut capture,
                &mut None,
                &mut session,
                &mut chain,
                StreamingEndReason::Completed,
            )
            .await;

        assert_streaming_recovery_output(&mut daemon, &mut state, &output).await;
        assert_eq!(batch_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn empty_completed_stream_of_silence_is_not_recovered() {
        let dir = TempDir::new().unwrap();
        let output = dir.path().join("recovered.txt");
        let batch_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let fake = Arc::new(FakeStreamingTranscriber {
            mode: FakeStreamingMode::Error,
            recovered_text: "a hallucination",
            batch_calls: batch_calls.clone(),
        });
        let mut daemon = recovery_test_daemon(fake, &output);
        let mut state = State::Streaming {
            started_at: Instant::now(),
            model_override: None,
            partial_buffer: String::new(),
            finalized_text: String::new(),
            typed_chars: 0,
            file_output_path: Some(output.clone()),
        };
        let mut capture: Option<Box<dyn AudioCapture>> =
            Some(Box::new(FakeCapture(Some(vec![-0.21; 16_000]))));
        let mut session = Some(StreamingSession::new(0));
        let mut chain = Some(Vec::new());

        daemon
            .end_streaming(
                &mut state,
                &mut capture,
                &mut None,
                &mut session,
                &mut chain,
                StreamingEndReason::Completed,
            )
            .await;

        assert!(daemon.transcription_task.is_none());
        assert!(!matches!(state, State::Transcribing { .. }));
        assert_eq!(batch_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    /// Runs in a process of its own so the log capture is the only
    /// subscriber when the feedback warning's call site is first reached.
    #[tokio::test]
    async fn streaming_stop_plays_the_stop_cue_once() {
        if !crate::test_support::own_process(
            "daemon::tests::streaming_stop_plays_the_stop_cue_once",
            |_| {},
        ) {
            return;
        }
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("stop.wav"), b"not a wav").unwrap();
        let feedback_config = crate::config::AudioFeedbackConfig {
            enabled: true,
            theme: dir.path().to_string_lossy().into_owned(),
            ..Default::default()
        };
        let fake = Arc::new(FakeStreamingTranscriber {
            mode: FakeStreamingMode::Error,
            recovered_text: "unused",
            batch_calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        });
        let mut daemon = recovery_test_daemon(fake, &dir.path().join("out.txt"));
        daemon.audio_feedback = Some(AudioFeedback::new(&feedback_config).unwrap());
        let log = crate::test_support::LogCapture::at(tracing::Level::WARN);
        let mut capture: Option<Box<dyn AudioCapture>> =
            Some(Box::new(FakeCapture(Some(recovery_samples()))));
        let mut chain = Some(Vec::new());

        daemon
            .request_streaming_stop(&mut capture, &mut chain, true)
            .await;
        assert_eq!(
            log.text().matches("Failed to play feedback sound").count(),
            1
        );

        daemon
            .request_streaming_stop(&mut capture, &mut chain, true)
            .await;
        assert_eq!(
            log.text().matches("Failed to play feedback sound").count(),
            1
        );
    }

    /// #1141: `no_feedback_override` suppresses every cue (start, stop,
    /// complete, cancel, error) for that recording only and leaves subsequent
    /// recordings with feedback enabled.
    #[tokio::test]
    async fn no_feedback_override_suppresses_only_one_recording() {
        if !own_scratch_process("daemon::tests::no_feedback_override_suppresses_only_one_recording")
        {
            return;
        }
        let dir = TempDir::new().unwrap();
        for cue in [
            "start.wav",
            "stop.wav",
            "complete.wav",
            "cancel.wav",
            "error.wav",
        ] {
            fs::write(dir.path().join(cue), b"not a wav").unwrap();
        }
        let feedback_config = crate::config::AudioFeedbackConfig {
            enabled: true,
            theme: dir.path().to_string_lossy().into_owned(),
            ..Default::default()
        };
        let mut config = Config::default();
        config.whisper.on_demand_loading = false;
        let mut daemon = Daemon::new(config, None);
        daemon.audio_feedback = Some(AudioFeedback::new(&feedback_config).unwrap());
        let log = crate::test_support::LogCapture::at(tracing::Level::WARN);

        let runtime_dir = Config::runtime_dir();
        fs::create_dir_all(&runtime_dir).unwrap();
        let override_path = runtime_dir.join("no_feedback_override");
        fs::write(&override_path, "true").unwrap();

        daemon.prepare_for_recording(None);
        assert!(
            !override_path.exists(),
            "no_feedback_override should be consumed at recording start"
        );
        daemon.update_state("recording");
        daemon.play_feedback(SoundEvent::RecordingStart);
        daemon.play_feedback(SoundEvent::RecordingStop);
        daemon.play_feedback(SoundEvent::TranscriptionComplete);
        daemon.play_feedback(SoundEvent::Error);

        // Cancelling the suppressed recording must also stay silent and reset
        // suppression when returning to idle.
        let mut state = State::Recording {
            started_at: std::time::Instant::now(),
            model_override: None,
        };
        daemon
            .cancel_requested_session(
                &mut state, &mut None, &mut None, &mut None, &mut None, &mut None,
            )
            .await;
        assert!(state.is_idle());
        assert_eq!(
            log.text().matches("Failed to play feedback sound").count(),
            0,
            "every cue during the --no-feedback recording must be suppressed"
        );

        // Next recording without the override plays feedback normally again.
        daemon.prepare_for_recording(None);
        daemon.update_state("recording");
        daemon.play_feedback(SoundEvent::RecordingStart);
        daemon.play_feedback(SoundEvent::RecordingStop);
        assert_eq!(
            log.text().matches("Failed to play feedback sound").count(),
            2,
            "subsequent recordings must play feedback normally"
        );
    }

    #[tokio::test]
    async fn streaming_stop_watchdog_recovers_when_backend_never_ends() {
        let dir = TempDir::new().unwrap();
        let output = dir.path().join("recovered.txt");
        let batch_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let fake = Arc::new(FakeStreamingTranscriber {
            mode: FakeStreamingMode::NeverEndsAfterStop,
            recovered_text: "recovered dictation",
            batch_calls: batch_calls.clone(),
        });
        let mut daemon = recovery_test_daemon(fake.clone(), &output);
        let (samples_tx, samples_rx) = tokio::sync::mpsc::channel(1);
        let mut streaming_handle = Some(fake.start_stream(samples_rx).unwrap());
        drop(samples_tx);
        let mut state = State::Streaming {
            started_at: Instant::now(),
            model_override: None,
            partial_buffer: String::new(),
            finalized_text: String::new(),
            typed_chars: 0,
            file_output_path: Some(output.clone()),
        };
        let mut capture: Option<Box<dyn AudioCapture>> =
            Some(Box::new(FakeCapture(Some(recovery_samples()))));
        let mut streaming_session = Some(StreamingSession::new(0));
        let mut streaming_chain = Some(Vec::new());

        daemon
            .request_streaming_stop(&mut capture, &mut streaming_chain, true)
            .await;
        assert!(capture.is_none());
        assert!(streaming_chain.is_none());
        assert!(daemon.streaming_stop_deadline.is_some());

        let completed = tokio::time::timeout(
            Duration::from_millis(100),
            daemon.end_streaming(
                &mut state,
                &mut capture,
                &mut streaming_handle,
                &mut streaming_session,
                &mut streaming_chain,
                StreamingEndReason::Failed(None),
            ),
        )
        .await;

        assert!(
            completed.is_ok(),
            "watchdog teardown must not await a backend that accepted stop without Ended"
        );
        assert_streaming_recovery_output(&mut daemon, &mut state, &output).await;
        assert_eq!(batch_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn buffered_streaming_text_uses_the_file_target_selected_at_start() {
        let dir = TempDir::new().unwrap();
        let output = dir.path().join("streaming-output.txt");
        let batch_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let fake = Arc::new(FakeStreamingTranscriber {
            mode: FakeStreamingMode::Error,
            recovered_text: "unused",
            batch_calls: batch_calls.clone(),
        });
        let mut daemon = recovery_test_daemon(fake.clone(), &output);
        let (_samples_tx, samples_rx) = tokio::sync::mpsc::channel(1);
        let mut streaming_handle = Some(fake.start_stream(samples_rx).unwrap());
        let mut state = State::Streaming {
            started_at: Instant::now(),
            model_override: None,
            partial_buffer: String::new(),
            finalized_text: String::new(),
            typed_chars: 0,
            file_output_path: Some(output.clone()),
        };
        let mut capture = None;
        let mut streaming_session = Some(StreamingSession::new(0));
        streaming_session
            .as_mut()
            .unwrap()
            .commit_segment_silent("buffered dictation");
        let mut streaming_chain = None;

        daemon
            .end_streaming(
                &mut state,
                &mut capture,
                &mut streaming_handle,
                &mut streaming_session,
                &mut streaming_chain,
                StreamingEndReason::Completed,
            )
            .await;
        // A completed file-output session writes its own text, through the
        // same processing and file delivery as before recovery existed.
        assert!(daemon.transcription_task.is_none());
        assert!(state.is_idle());
        assert_eq!(fs::read_to_string(&output).unwrap(), "buffered dictation\n");
        assert!(!output.with_file_name("configured-output.txt").exists());
        assert_eq!(batch_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    fn non_file_streaming_state() -> State {
        State::Streaming {
            started_at: Instant::now(),
            model_override: None,
            partial_buffer: String::new(),
            finalized_text: String::new(),
            typed_chars: 0,
            file_output_path: None,
        }
    }

    /// Finals that arrive after a stop disowned the typing surface are held
    /// silently. When nothing was typed, they are the whole dictation and
    /// go through the batch result path instead of being dropped.
    #[tokio::test]
    async fn disowned_late_text_is_delivered_through_the_batch_path() {
        let dir = TempDir::new().unwrap();
        let fake = Arc::new(FakeStreamingTranscriber {
            mode: FakeStreamingMode::Error,
            recovered_text: "unused",
            batch_calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        });
        let mut daemon = recovery_test_daemon(fake, &dir.path().join("out.txt"));
        let mut state = non_file_streaming_state();
        let mut session = Some(StreamingSession::new(0));
        session
            .as_mut()
            .unwrap()
            .commit_segment_silent("late words");
        let mut chain: Option<Vec<Box<dyn TextOutput>>> = None;

        daemon
            .end_streaming(
                &mut state,
                &mut None,
                &mut None,
                &mut session,
                &mut chain,
                StreamingEndReason::Completed,
            )
            .await;

        assert!(matches!(state, State::Transcribing { .. }));
        let task = daemon
            .transcription_task
            .take()
            .expect("late text must reach the batch result path");
        assert_eq!(task.await.unwrap().unwrap(), "late words");
    }

    /// With the typing surface still attached, the session's text already
    /// went through the output chain, so a failed delivery leaves
    /// typed_chars at zero. That text must not be sent a second time.
    #[tokio::test]
    async fn text_that_went_through_the_chain_is_not_redelivered() {
        let dir = TempDir::new().unwrap();
        let fake = Arc::new(FakeStreamingTranscriber {
            mode: FakeStreamingMode::Error,
            recovered_text: "unused",
            batch_calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        });
        let mut daemon = recovery_test_daemon(fake, &dir.path().join("out.txt"));
        let mut state = non_file_streaming_state();
        let mut session = Some(StreamingSession::new(0));
        session
            .as_mut()
            .unwrap()
            .commit_segment_silent("already attempted");
        let mut chain: Option<Vec<Box<dyn TextOutput>>> = Some(Vec::new());

        daemon
            .end_streaming(
                &mut state,
                &mut None,
                &mut None,
                &mut session,
                &mut chain,
                StreamingEndReason::Completed,
            )
            .await;

        assert!(daemon.transcription_task.is_none());
        assert!(state.is_idle());
    }

    /// Every streaming stop logs, at info, how long it took from the stop
    /// request to the last text being delivered, with the engine's name. A
    /// cancelled session logs nothing.
    #[test]
    fn a_streaming_stop_logs_the_time_to_delivered_text() {
        let test = "daemon::tests::a_streaming_stop_logs_the_time_to_delivered_text";
        if !crate::test_support::own_process(test, |_| {}) {
            return;
        }
        let capture = crate::test_support::LogCapture::at(tracing::Level::INFO);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut config = Config {
                engine: TranscriptionEngine::ElevenLabs,
                state_file: None,
                ..Config::default()
            };
            config.audio.feedback.enabled = false;
            let mut daemon = Daemon::new(config, None);
            let mut state = non_file_streaming_state();
            let typed = Arc::new(std::sync::Mutex::new(None));
            let mut chain: Option<Vec<Box<dyn TextOutput>>> =
                Some(vec![Box::new(RecordingOutput {
                    got: typed.clone(),
                    succeed: true,
                })]);
            let mut session = Some(StreamingSession::new(0));
            session
                .as_mut()
                .unwrap()
                .commit_segment(chain.as_ref().unwrap(), "Hello.", None, None, None)
                .await
                .unwrap();
            daemon
                .request_streaming_stop(&mut None, &mut chain, true)
                .await;
            session.as_mut().unwrap().commit_segment_silent(" World.");
            daemon
                .end_streaming(
                    &mut state,
                    &mut None,
                    &mut None,
                    &mut session,
                    &mut chain,
                    StreamingEndReason::Completed,
                )
                .await;
            assert_eq!(typed.lock().unwrap().as_deref(), Some(" World."));

            // Cancelled after its stop: nothing was delivered to time.
            let mut state = non_file_streaming_state();
            let mut chain: Option<Vec<Box<dyn TextOutput>>> = Some(Vec::new());
            let mut session = Some(StreamingSession::new(0));
            daemon
                .request_streaming_stop(&mut None, &mut chain, true)
                .await;
            daemon
                .teardown_streaming_to_idle(
                    &mut state,
                    &mut None,
                    &mut None,
                    &mut session,
                    &mut chain,
                    osd::session::OutcomeKind::Cancelled,
                    true,
                )
                .await;
        });
        let logged = capture.text();
        let lines: Vec<&str> = logged
            .lines()
            .filter(|line| line.contains("Streaming stop to delivered text: "))
            .collect();
        assert_eq!(lines.len(), 1, "{logged}");
        assert!(
            lines[0].contains(" ms (elevenlabs engine, typed at the cursor)"),
            "{logged}"
        );
    }

    /// A push-to-talk or signal stop takes the typing surface away from an
    /// ElevenLabs session as from any other streaming backend. Its last
    /// phrase, which the stop's commit answers, arrives held and is typed
    /// once when the session ends.
    #[tokio::test]
    async fn an_elevenlabs_stop_disowns_the_typing_surface_like_any_other() {
        for engine in [TranscriptionEngine::ElevenLabs, TranscriptionEngine::Soniox] {
            let mut config = Config {
                engine,
                ..Config::default()
            };
            config.audio.feedback.enabled = false;
            let mut daemon = Daemon::new(config, None);
            let mut state = non_file_streaming_state();
            let mut chain: Option<Vec<Box<dyn TextOutput>>> = Some(Vec::new());

            daemon
                .stop_active_recording(&mut state, &mut None, &mut chain, &mut None)
                .await;

            assert!(chain.is_none(), "{engine}");
            assert!(daemon.disowned_streaming_chain.is_some(), "{engine}");
            assert!(daemon.streaming_stop_deadline.is_some(), "{engine}");
        }
    }

    /// A stop that disowns the typing surface holds what the backend sends
    /// after it. When earlier text was typed, the held tail must still be
    /// typed after it, once, when the session ends. Deepgram sends the
    /// segment spoken last only in answer to the stop, so `voxtype record
    /// stop` hits this on every dictation with a pause in it.
    #[tokio::test]
    async fn text_held_after_a_disowning_stop_follows_the_typed_text() {
        let dir = TempDir::new().unwrap();
        let fake = Arc::new(FakeStreamingTranscriber {
            mode: FakeStreamingMode::Error,
            recovered_text: "unused",
            batch_calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        });
        let mut daemon = recovery_test_daemon(fake, &dir.path().join("out.txt"));
        let mut state = non_file_streaming_state();
        let typed = Arc::new(std::sync::Mutex::new(None));
        let mut chain: Option<Vec<Box<dyn TextOutput>>> = Some(vec![Box::new(RecordingOutput {
            got: typed.clone(),
            succeed: true,
        })]);
        let mut session = Some(StreamingSession::new(0));
        session
            .as_mut()
            .unwrap()
            .commit_segment(chain.as_ref().unwrap(), "Hello world.", None, None, None)
            .await
            .unwrap();
        // A second stop while the backend drains (record stop pressed
        // twice, or silence auto-stop then record stop) must not lose it.
        for _ in 0..2 {
            daemon
                .request_streaming_stop(&mut None, &mut chain, true)
                .await;
        }
        assert!(chain.is_none());
        session
            .as_mut()
            .unwrap()
            .commit_segment_silent(" How are you?");

        daemon
            .end_streaming(
                &mut state,
                &mut None,
                &mut None,
                &mut session,
                &mut chain,
                StreamingEndReason::Completed,
            )
            .await;

        assert_eq!(typed.lock().unwrap().as_deref(), Some(" How are you?"));
        assert!(daemon.transcription_task.is_none());
        assert!(state.is_idle());
    }

    /// `[output] streaming_commit = "on_stop"`: the engine transcribes live, the
    /// session types nothing while recording, and the whole transcript goes
    /// through the batch result path once, on stop. Each test drives the
    /// real start, event routing, stop and result paths, in a process of its
    /// own: the per-recording override files live in a scratch runtime
    /// directory, and with no display or session bus nothing can reach the
    /// desktop.
    mod streaming_commit_on_stop {
        use super::*;
        use crate::config::{PostProcessConfig, Profile, VocabularyConfig};

        fn in_scratch_runtime(test: &str) -> bool {
            own_scratch_process(&format!("daemon::tests::streaming_commit_on_stop::{test}"))
        }

        /// Output that records every piece of text it is handed.
        #[derive(Clone, Default)]
        struct Deliveries(Arc<std::sync::Mutex<Vec<String>>>);

        impl Deliveries {
            fn chain(&self) -> Vec<Box<dyn TextOutput>> {
                vec![Box::new(self.clone())]
            }

            fn all(&self) -> Vec<String> {
                self.0.lock().unwrap().clone()
            }
        }

        #[async_trait::async_trait]
        impl TextOutput for Deliveries {
            async fn output(
                &self,
                text: &str,
            ) -> std::result::Result<(), crate::error::OutputError> {
                self.0.lock().unwrap().push(text.to_string());
                Ok(())
            }
            async fn is_available(&self) -> bool {
                true
            }
            fn name(&self) -> &'static str {
                "deliveries"
            }
        }

        /// The typing surface a streaming session would type through
        /// (`live`), and the output the batch result path delivers to
        /// (`delivered`).
        #[derive(Default)]
        struct Outputs {
            live: Deliveries,
            delivered: Deliveries,
        }

        fn config(buffered: bool) -> Config {
            let mut config = Config {
                state_file: None,
                ..Default::default()
            };
            config.audio.feedback.enabled = false;
            config.vad.enabled = false;
            config.osd.enabled = false;
            config.output.streaming_commit = if buffered {
                crate::config::StreamingCommit::OnStop
            } else {
                crate::config::StreamingCommit::Live
            };
            config.output.wait_for_modifier_release = false;
            config.output.fallback_to_clipboard = false;
            config.output.notification.on_recording_start = false;
            config.output.notification.on_recording_stop = false;
            config.output.notification.on_transcription = false;
            config.output.post_process = Some(PostProcessConfig {
                command: "sed 's/^/POST:/'".to_string(),
                timeout_ms: 5000,
                trim: true,
                fallback_on_empty: true,
                edit_list: false,
                ..Default::default()
            });
            config
                .text
                .replacements
                .insert("vox type".to_string(), "voxtype".to_string());
            config
        }

        fn daemon(config: Config, outputs: &Outputs) -> Daemon {
            daemon_with(
                config,
                outputs,
                Arc::new(FakeStreamingTranscriber {
                    mode: FakeStreamingMode::NeverEndsAfterStop,
                    recovered_text: "unused",
                    batch_calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                }),
            )
        }

        fn daemon_with(
            config: Config,
            outputs: &Outputs,
            transcriber: Arc<dyn Transcriber>,
        ) -> Daemon {
            let mut daemon = Daemon::new(config, None);
            daemon.transcriber_preloaded = Some(transcriber);
            daemon.history_test_capture = Some(Box::new(FakeCapture(Some(recovery_samples()))));
            daemon.history_test_streaming_chain = Some(outputs.live.chain());
            daemon.history_test_output_chain = Some(outputs.delivered.chain());
            daemon
        }

        fn partial(text: &str) -> StreamingEvent {
            StreamingEvent::Partial {
                text: text.to_string(),
                segment_id: 0,
            }
        }

        fn final_(text: &str) -> StreamingEvent {
            StreamingEvent::Final {
                text: text.to_string(),
                segment_id: 0,
            }
        }

        /// The streaming locals the event loop keeps for one session.
        struct Session {
            state: State,
            capture: Option<Box<dyn AudioCapture>>,
            handle: Option<StreamHandle>,
            session: Option<StreamingSession>,
            chain: Option<Vec<Box<dyn TextOutput>>>,
        }

        impl Session {
            async fn start(daemon: &mut Daemon) -> Self {
                let mut s = Session {
                    state: State::Idle,
                    capture: None,
                    handle: None,
                    session: None,
                    chain: None,
                };
                assert!(
                    daemon
                        .try_start_streaming(
                            &mut s.state,
                            &mut s.capture,
                            &mut s.handle,
                            &mut s.session,
                            &mut s.chain,
                            None,
                            false,
                        )
                        .await
                );
                s
            }

            async fn event(&mut self, daemon: &mut Daemon, event: StreamingEvent) {
                daemon
                    .handle_streaming_event(
                        Some(event),
                        &mut self.state,
                        &mut self.capture,
                        &mut self.handle,
                        &mut self.session,
                        &mut self.chain,
                    )
                    .await;
            }

            /// `voxtype record stop`, the silence timeout's path too.
            async fn stop(&mut self, daemon: &mut Daemon) {
                daemon
                    .stop_active_recording(
                        &mut self.state,
                        &mut self.capture,
                        &mut self.chain,
                        &mut None,
                    )
                    .await;
            }

            /// The backend's `Ended`, then whatever transcription task the
            /// end handed to the batch result path, run to completion.
            async fn end(&mut self, daemon: &mut Daemon) {
                self.event(daemon, StreamingEvent::Ended).await;
                if let Some(task) = daemon.transcription_task.take() {
                    daemon
                        .handle_transcription_result(&mut self.state, task.await)
                        .await;
                }
                assert!(self.state.is_idle());
            }
        }

        /// Partials are held, a Final folds the held partial in, a Replace
        /// trims the raw partial by its backspace count, and a partial the
        /// backend never confirms is kept. Nothing is typed until the
        /// stop; then text processing runs over the whole transcript (the
        /// "vox type" replacement spans the Final and the Replace), then
        /// the post-process command, and the result is delivered once.
        #[tokio::test]
        async fn holds_the_transcript_and_delivers_it_once_on_stop() {
            if !in_scratch_runtime("holds_the_transcript_and_delivers_it_once_on_stop") {
                return;
            }
            let outputs = Outputs::default();
            let mut daemon = daemon(config(true), &outputs);
            let mut s = Session::start(&mut daemon).await;

            for event in [
                partial("Hello world"),
                final_(". I use vox"),
                partial(" tipe"),
                StreamingEvent::Replace {
                    backspace: 4,
                    text: "type daily.".to_string(),
                    segment_id: 1,
                },
            ] {
                s.event(&mut daemon, event).await;
                assert_eq!(
                    outputs.live.all(),
                    Vec::<String>::new(),
                    "typed while recording"
                );
                assert_eq!(outputs.delivered.all(), Vec::<String>::new());
            }
            s.stop(&mut daemon).await;
            // The backend drains after the stop: a partial it never confirms.
            s.event(&mut daemon, partial(" Bye")).await;
            assert_eq!(outputs.delivered.all(), Vec::<String>::new());
            s.end(&mut daemon).await;

            assert_eq!(
                outputs.delivered.all(),
                vec!["POST:Hello world. I use voxtype daily. Bye".to_string()]
            );
            assert_eq!(outputs.live.all(), Vec::<String>::new());
        }

        /// Control for the test above: with the option off, the same session
        /// types as it goes, and nothing goes through the batch path.
        #[tokio::test]
        async fn incremental_streaming_still_types_as_it_goes() {
            if !in_scratch_runtime("incremental_streaming_still_types_as_it_goes") {
                return;
            }
            let outputs = Outputs::default();
            let mut daemon = daemon(config(false), &outputs);
            let mut s = Session::start(&mut daemon).await;

            s.event(&mut daemon, partial("Hello world")).await;
            assert_eq!(outputs.live.all(), vec!["Hello world".to_string()]);
            s.event(&mut daemon, final_(". I use it")).await;
            s.stop(&mut daemon).await;
            s.end(&mut daemon).await;

            assert_eq!(outputs.live.all().concat(), "Hello world. I use it");
            assert_eq!(outputs.delivered.all(), Vec::<String>::new());
        }

        /// The profile a recording names applies to the buffered transcript:
        /// its vocabulary joins "pipe" (a partial) and "wire" (the Final),
        /// and its post-process command replaces the default one.
        #[tokio::test]
        async fn applies_the_recording_profile_once_on_stop() {
            if !in_scratch_runtime("applies_the_recording_profile_once_on_stop") {
                return;
            }
            let mut config = config(true);
            config.profiles.insert(
                "calendar".to_string(),
                Profile {
                    vocabulary: VocabularyConfig {
                        terms: vec!["PipeWire".to_string()],
                        terms_file: None,
                    },
                    post_process_command: Some("sed 's/^/CALENDAR:/'".to_string()),
                    post_process_timeout_ms: Some(5000),
                    ..Profile::default()
                },
            );
            let outputs = Outputs::default();
            let mut daemon = daemon(config, &outputs);
            cli_names_profile("calendar");

            let mut s = Session::start(&mut daemon).await;
            s.event(&mut daemon, partial("pipe")).await;
            s.event(&mut daemon, final_(" wire works")).await;
            s.stop(&mut daemon).await;
            s.end(&mut daemon).await;

            assert_eq!(
                outputs.delivered.all(),
                vec!["CALENDAR:PipeWire works".to_string()]
            );
            assert_eq!(outputs.live.all(), Vec::<String>::new());
        }

        /// `voxtype record start --file=PATH`: the transcript is written to
        /// the file once, after processing and post-processing, and is not
        /// typed. Append mode would show a second write.
        #[tokio::test]
        async fn a_file_override_is_written_once_and_not_typed() {
            if !in_scratch_runtime("a_file_override_is_written_once_and_not_typed") {
                return;
            }
            let dir = TempDir::new().unwrap();
            let target = dir.path().join("dictation.txt");
            let mut config = config(true);
            config.output.file_mode = FileMode::Append;
            let outputs = Outputs::default();
            let mut daemon = daemon(config, &outputs);
            let runtime = Config::runtime_dir();
            fs::create_dir_all(&runtime).unwrap();
            fs::write(
                runtime.join("output_mode_override"),
                format!("file:{}", target.display()),
            )
            .unwrap();

            let mut s = Session::start(&mut daemon).await;
            s.event(&mut daemon, final_("hello vox")).await;
            s.event(&mut daemon, final_(" type")).await;
            s.stop(&mut daemon).await;
            s.end(&mut daemon).await;

            assert_eq!(fs::read_to_string(&target).unwrap(), "POST:hello voxtype\n");
            assert_eq!(outputs.live.all(), Vec::<String>::new());
            assert_eq!(outputs.delivered.all(), Vec::<String>::new());
            assert!(!runtime.join("output_mode_override").exists());
        }

        /// Soniox ends an utterance with an empty Final when its finalized
        /// tokens equal the partial it already sent, as it does at stop. That
        /// partial is the transcript and must be delivered.
        #[tokio::test]
        async fn an_empty_final_keeps_the_partial_it_confirms() {
            if !in_scratch_runtime("an_empty_final_keeps_the_partial_it_confirms") {
                return;
            }
            let outputs = Outputs::default();
            let mut daemon = daemon(config(true), &outputs);
            let mut s = Session::start(&mut daemon).await;
            s.event(&mut daemon, partial("Hello world")).await;
            s.event(&mut daemon, final_("")).await;
            s.stop(&mut daemon).await;
            s.end(&mut daemon).await;

            assert_eq!(
                outputs.delivered.all(),
                vec!["POST:Hello world".to_string()]
            );
            assert_eq!(outputs.live.all(), Vec::<String>::new());
        }

        /// Cancel discards the held transcript: nothing is delivered, and
        /// since nothing was typed, nothing is backspaced either.
        #[tokio::test]
        async fn cancel_discards_the_transcript() {
            if !in_scratch_runtime("cancel_discards_the_transcript") {
                return;
            }
            let outputs = Outputs::default();
            let mut daemon = daemon(config(true), &outputs);
            StreamingSession::take_test_backspaces();
            let mut s = Session::start(&mut daemon).await;
            s.event(&mut daemon, partial("Hello")).await;
            s.event(&mut daemon, final_(" world.")).await;

            daemon
                .cancel_requested_session(
                    &mut s.state,
                    &mut s.capture,
                    &mut s.handle,
                    &mut s.session,
                    &mut s.chain,
                    &mut None,
                )
                .await;

            assert!(s.state.is_idle());
            assert!(s.session.is_none());
            assert!(daemon.transcription_task.is_none());
            assert_eq!(
                StreamingSession::take_test_backspaces(),
                Vec::<usize>::new()
            );
            assert_eq!(outputs.live.all(), Vec::<String>::new());
            assert_eq!(outputs.delivered.all(), Vec::<String>::new());
        }

        /// `[output] streaming_preview_file`: the file shows what the session
        /// has heard while nothing is typed, keeps the whole transcript while
        /// it is processed and delivered, and is emptied once the dictation
        /// is over.
        #[tokio::test]
        async fn the_preview_file_follows_the_session_until_delivery() {
            if !in_scratch_runtime("the_preview_file_follows_the_session_until_delivery") {
                return;
            }
            let dir = TempDir::new().unwrap();
            let path = dir.path().join("live_text");
            fs::write(&path, "left over").unwrap();
            let mut config = config(true);
            config.output.streaming_preview_file = Some(path.display().to_string());
            let outputs = Outputs::default();
            let mut daemon = daemon(config, &outputs);
            let read = || fs::read_to_string(&path).unwrap();

            let mut s = Session::start(&mut daemon).await;
            assert_eq!(read(), "", "a new session empties the file");
            s.event(&mut daemon, partial("Hello")).await;
            assert_eq!(read(), "Hello");
            s.event(&mut daemon, final_(" world.")).await;
            s.stop(&mut daemon).await;
            s.event(&mut daemon, StreamingEvent::Ended).await;
            assert_eq!(read(), "Hello world.", "kept while it is delivered");
            assert_eq!(outputs.delivered.all(), Vec::<String>::new());

            let task = daemon.transcription_task.take().expect("delivery");
            daemon
                .handle_transcription_result(&mut s.state, task.await)
                .await;
            assert!(s.state.is_idle());
            assert_eq!(
                outputs.delivered.all(),
                vec!["POST:Hello world.".to_string()]
            );
            assert_eq!(read(), "");
        }

        /// A cancelled session leaves an empty preview file.
        #[tokio::test]
        async fn cancel_empties_the_preview_file() {
            if !in_scratch_runtime("cancel_empties_the_preview_file") {
                return;
            }
            let dir = TempDir::new().unwrap();
            let path = dir.path().join("live_text");
            let mut config = config(true);
            config.output.streaming_preview_file = Some(path.display().to_string());
            let outputs = Outputs::default();
            let mut daemon = daemon(config, &outputs);
            let mut s = Session::start(&mut daemon).await;
            s.event(&mut daemon, partial(" Hello")).await;
            assert_eq!(fs::read_to_string(&path).unwrap(), "Hello");
            daemon
                .cancel_requested_session(
                    &mut s.state,
                    &mut s.capture,
                    &mut s.handle,
                    &mut s.session,
                    &mut s.chain,
                    &mut None,
                )
                .await;
            assert!(s.state.is_idle());
            assert_eq!(fs::read_to_string(&path).unwrap(), "");
            assert!(daemon.streaming_preview.is_none());
        }

        /// A streaming engine whose batch path fails.
        struct FailingBatch(FakeStreamingTranscriber);

        impl Transcriber for FailingBatch {
            fn transcribe(&self, _samples: &[f32]) -> TranscriptionResult {
                Err(crate::error::TranscribeError::InferenceFailed(
                    "planned failure".into(),
                ))
            }

            fn as_streaming(&self) -> Option<&dyn crate::transcribe::StreamingTranscriber> {
                Some(&self.0)
            }
        }

        fn engine(
            batch_text: &'static str,
            calls: &Arc<std::sync::atomic::AtomicUsize>,
        ) -> FakeStreamingTranscriber {
            FakeStreamingTranscriber {
                mode: FakeStreamingMode::NeverEndsAfterStop,
                recovered_text: batch_text,
                batch_calls: calls.clone(),
            }
        }

        /// One buffered session that streams "Hello word. I use vox" and
        /// stops; what the batch result path delivered.
        async fn deliver_with(final_pass: bool, transcriber: Arc<dyn Transcriber>) -> Vec<String> {
            let mut config = config(true);
            config.output.streaming_final_pass = final_pass;
            let outputs = Outputs::default();
            let mut daemon = daemon_with(config, &outputs, transcriber);
            let mut s = Session::start(&mut daemon).await;
            s.event(&mut daemon, final_("Hello word.")).await;
            s.event(&mut daemon, partial(" I use vox")).await;
            s.stop(&mut daemon).await;
            s.end(&mut daemon).await;
            assert_eq!(outputs.live.all(), Vec::<String>::new());
            outputs.delivered.all()
        }

        /// `[output] streaming_final_pass`: the recording the capture kept
        /// is transcribed once more by the engine's batch path, and that
        /// text, not the streamed one, goes through text processing and
        /// post-processing. Off, the batch path is never called.
        #[tokio::test]
        async fn the_final_pass_replaces_the_streamed_transcript() {
            if !in_scratch_runtime("the_final_pass_replaces_the_streamed_transcript") {
                return;
            }
            let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let batch = "Hello world. I use vox type.";
            assert_eq!(
                deliver_with(true, Arc::new(engine(batch, &calls))).await,
                vec!["POST:Hello world. I use voxtype.".to_string()]
            );
            assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);

            assert_eq!(
                deliver_with(false, Arc::new(engine(batch, &calls))).await,
                vec!["POST:Hello word. I use vox".to_string()]
            );
            assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        }

        /// A final pass that fails, or finds no words, delivers the
        /// streamed transcript instead.
        #[tokio::test]
        async fn a_failed_or_empty_final_pass_keeps_the_streamed_transcript() {
            if !in_scratch_runtime("a_failed_or_empty_final_pass_keeps_the_streamed_transcript") {
                return;
            }
            let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let streamed = vec!["POST:Hello word. I use vox".to_string()];
            assert_eq!(
                deliver_with(true, Arc::new(FailingBatch(engine("unused", &calls)))).await,
                streamed
            );
            assert_eq!(
                deliver_with(true, Arc::new(engine(" ", &calls))).await,
                streamed
            );
            assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        }

        /// The final pass belongs to `on_stop`: a live session whose text
        /// arrived after the stop disowned its typing surface delivers that
        /// text without one.
        #[tokio::test]
        async fn the_final_pass_is_only_for_on_stop_sessions() {
            if !in_scratch_runtime("the_final_pass_is_only_for_on_stop_sessions") {
                return;
            }
            let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let mut config = config(false);
            config.output.streaming_final_pass = true;
            let outputs = Outputs::default();
            let mut daemon = daemon_with(config, &outputs, Arc::new(engine("batch", &calls)));
            let mut s = Session::start(&mut daemon).await;
            s.stop(&mut daemon).await;
            s.event(&mut daemon, final_("late words")).await;
            s.end(&mut daemon).await;
            assert_eq!(outputs.delivered.all(), vec!["POST:late words".to_string()]);
            assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        }

        /// Sentence mode over a model that must not be asked for anything.
        fn sentence_daemon(outputs: &Outputs, profile: Option<&str>) -> Daemon {
            struct Unused;
            impl Transcriber for Unused {
                fn transcribe(&self, _samples: &[f32]) -> TranscriptionResult {
                    panic!("no audio was given")
                }
            }
            let mut config = config(false);
            config.streaming = Some(crate::config::StreamingConfig {
                sentence_mode: true,
                profile: profile.map(str::to_string),
                ..Default::default()
            });
            let sentences = crate::transcribe::sentence_config(
                &config,
                config.sentence_streaming().expect("sentence mode is on"),
            );
            let engine = crate::transcribe::SlidingWindowStreamingTranscriber::sentences(
                Arc::new(Unused),
                sentences,
            );
            daemon_with(config, outputs, Arc::new(engine))
        }

        /// `[streaming] profile`: only that profile's recordings are live.
        #[tokio::test]
        async fn only_the_live_profile_is_live() {
            if !in_scratch_runtime("only_the_live_profile_is_live") {
                return;
            }
            let outputs = Outputs::default();
            let mut daemon = sentence_daemon(&outputs, Some("live"));
            for other in [None, Some("notes".to_string())] {
                daemon.recording_profile = other;
                let mut state = State::Idle;
                let started = daemon
                    .try_start_streaming(
                        &mut state, &mut None, &mut None, &mut None, &mut None, None, false,
                    )
                    .await;
                assert!(!started && state.is_idle());
            }
            daemon.recording_profile = Some("live".to_string());
            Session::start(&mut daemon).await;
        }

        /// A live dictation can last for hours: the microphone keeps none of
        /// its audio. An engine failure ends it instead of transcribing the
        /// recording again, and `record recover` finds nothing of a cancelled
        /// one.
        #[tokio::test]
        async fn sentence_mode_keeps_no_audio() {
            if !in_scratch_runtime("sentence_mode_keeps_no_audio") {
                return;
            }
            /// Returns speech at the stop, when it was asked to keep it.
            struct Mic(Vec<f32>);
            #[async_trait::async_trait]
            impl AudioCapture for Mic {
                async fn start(
                    &mut self,
                ) -> std::result::Result<
                    tokio::sync::mpsc::Receiver<Vec<f32>>,
                    crate::error::AudioError,
                > {
                    panic!("the warm microphone was not used")
                }
                async fn resume_warm(
                    &mut self,
                    retention: audio::CaptureRetention,
                ) -> std::result::Result<audio::WarmResume, crate::error::AudioError>
                {
                    if retention == audio::CaptureRetention::ChannelOnly {
                        self.0.clear();
                    }
                    Ok(audio::WarmResume {
                        chunk_rx: tokio::sync::mpsc::channel(1).1,
                        pre_roll: Vec::new(),
                    })
                }
                async fn stop(
                    &mut self,
                ) -> std::result::Result<Vec<f32>, crate::error::AudioError> {
                    Ok(std::mem::take(&mut self.0))
                }
                async fn get_samples(&mut self) -> Vec<f32> {
                    Vec::new()
                }
            }

            for cancel in [false, true] {
                let outputs = Outputs::default();
                let mut daemon = sentence_daemon(&outputs, None);
                daemon.history_test_capture = None;
                daemon.config.audio.warm_mic_secs = 30;
                daemon.warm_capture = Some(audio::pre_roll::WarmCapture {
                    capture: Box::new(Mic(recovery_samples().repeat(10))),
                    device: daemon.config.audio.device.clone(),
                    sample_rate: daemon.config.audio.sample_rate,
                    expires_at: tokio::time::Instant::now() + Duration::from_secs(30),
                });
                let mut s = Session::start(&mut daemon).await;
                if cancel {
                    daemon
                        .cancel_requested_session(
                            &mut s.state,
                            &mut s.capture,
                            &mut s.handle,
                            &mut s.session,
                            &mut s.chain,
                            &mut None,
                        )
                        .await;
                } else {
                    let error = crate::error::TranscribeError::InferenceFailed("planned".into());
                    s.event(&mut daemon, StreamingEvent::Error(error)).await;
                }
                assert!(s.state.is_idle());
                assert!(daemon.transcription_task.is_none());
                assert!(!daemon.cancelled_take.is_occupied());
                assert_eq!(outputs.delivered.all(), Vec::<String>::new());
            }
        }

        /// Another Whisper model is loaded by the model manager, which
        /// transcribes the whole recording.
        #[tokio::test]
        async fn another_whisper_model_is_not_live() {
            if !in_scratch_runtime("another_whisper_model_is_not_live") {
                return;
            }
            let outputs = Outputs::default();
            let mut daemon = sentence_daemon(&outputs, None);
            let active = daemon.config.whisper.model.clone();
            for (model, live) in [("some-other-model", false), (active.as_str(), true)] {
                let mut state = State::Idle;
                let started = daemon
                    .try_start_streaming(
                        &mut state,
                        &mut None,
                        &mut None,
                        &mut None,
                        &mut None,
                        Some(model.to_string()),
                        false,
                    )
                    .await;
                assert_eq!(started, live, "{model}");
            }
        }

        /// After an idle unload, one reloaded model serves live and ordinary
        /// dictation again.
        #[tokio::test]
        async fn an_unloaded_model_is_reloaded_once_for_both() {
            if !in_scratch_runtime("an_unloaded_model_is_reloaded_once_for_both") {
                return;
            }
            let outputs = Outputs::default();
            let mut daemon = sentence_daemon(&outputs, None);
            daemon.config.inference.unload_after_idle_secs = 60;
            daemon.model_manager = Some(ModelManager::new(&daemon.config.whisper, None));
            let engine = daemon.transcriber_preloaded.take().unwrap();
            let reloaded = engine.clone();
            daemon.model_load_task = Some(tokio::task::spawn_blocking(move || Ok(reloaded)));

            Session::start(&mut daemon).await;
            assert!(daemon.model_load_task.is_none());
            let manager = daemon.model_manager.as_mut().unwrap();
            assert!(Arc::ptr_eq(
                &manager.get_transcriber(None).unwrap(),
                &engine
            ));
            assert!(Arc::ptr_eq(
                daemon.transcriber_preloaded.as_ref().unwrap(),
                &engine
            ));
        }

        /// The engine asks for the stop; the daemon counts down, stops the
        /// microphone, and still types what the engine sends after that.
        #[tokio::test]
        async fn an_idle_live_dictation_stops() {
            if !in_scratch_runtime("an_idle_live_dictation_stops") {
                return;
            }
            let outputs = Outputs::default();
            let mut daemon = sentence_daemon(&outputs, None);
            let mut s = Session::start(&mut daemon).await;
            let warning = || {
                StreamingEvent::Idle(IdleEvent::Warning {
                    left: Duration::from_millis(9_900),
                })
            };

            s.event(&mut daemon, warning()).await;
            assert_eq!(daemon.idle_stop.unwrap().1, 10);
            s.event(&mut daemon, StreamingEvent::Idle(IdleEvent::Resumed))
                .await;
            assert!(daemon.idle_stop.is_none());
            assert!(s.capture.is_some());

            s.event(&mut daemon, final_("Hello")).await;
            s.event(&mut daemon, warning()).await;
            s.event(&mut daemon, StreamingEvent::Idle(IdleEvent::Stop))
                .await;
            assert!(daemon.idle_stop.is_none());
            assert!(s.capture.is_none(), "the microphone still runs");
            s.event(&mut daemon, final_(".")).await;
            s.end(&mut daemon).await;
            assert_eq!(outputs.live.all().concat(), "Hello.");
        }

        /// The startup warning that post-processing does not run while
        /// streaming holds only for streaming that types as it goes.
        #[tokio::test]
        async fn post_process_warning_is_only_for_incremental_streaming() {
            if !in_scratch_runtime("post_process_warning_is_only_for_incremental_streaming") {
                return;
            }
            for (buffered, warned) in [(false, true), (true, false)] {
                let log = crate::test_support::LogCapture::at(tracing::Level::WARN);
                let mut config = config(buffered);
                config.engine = TranscriptionEngine::Soniox;
                config.soniox = Some(crate::config::SonioxConfig::default());
                assert!(config.streaming_enabled());
                drop(Daemon::new(config, None));
                assert_eq!(
                    log.text().contains("output.post_process will NOT run"),
                    warned,
                    "streaming_commit on_stop = {buffered}: {}",
                    log.text()
                );
            }
        }

        /// #924: `record cancel` and `record stop --no-post-process` work
        /// while `streaming_commit = "on_stop"` is running post-processing.
        #[tokio::test]
        async fn cancel_and_skip_work_during_on_stop_post_processing() {
            if !in_scratch_runtime("cancel_and_skip_work_during_on_stop_post_processing") {
                return;
            }
            let dir = TempDir::new().unwrap();
            let started_marker = dir.path().join("started");
            let slow_cmd = format!(
                "touch '{}'; sleep 15; sed 's/^/POST:/'",
                started_marker.display()
            );
            let runtime = Config::runtime_dir();
            fs::create_dir_all(&runtime).unwrap();

            // 1. Live skip (`record stop --no-post-process`) delivers raw text.
            let mut cfg = config(true);
            cfg.output.post_process.as_mut().unwrap().command = slow_cmd.clone();
            let outputs = Outputs::default();
            let mut d = daemon(cfg, &outputs);
            let mut s = Session::start(&mut d).await;
            s.event(&mut d, final_("hello vox type")).await;
            s.stop(&mut d).await;

            let marker = started_marker.clone();
            let skip_path = runtime.join(SKIP_POST_PROCESS_FILE);
            let trigger_task = tokio::spawn(async move {
                while !marker.exists() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                fs::write(&skip_path, trigger_stamp()).unwrap();
            });
            s.end(&mut d).await;
            trigger_task.await.unwrap();

            assert!(s.state.is_idle());
            assert_eq!(
                outputs.delivered.all(),
                vec!["hello voxtype".to_string()],
                "skip must deliver raw text-processed transcript without POST: prefix"
            );

            // 2. Live cancel (`record cancel`) discards transcript and resets to idle.
            let _ = fs::remove_file(&started_marker);
            let mut cfg = config(true);
            cfg.output.post_process.as_mut().unwrap().command = slow_cmd;
            let outputs = Outputs::default();
            let mut d = daemon(cfg, &outputs);
            let mut s = Session::start(&mut d).await;
            s.event(&mut d, final_("discard me")).await;
            s.stop(&mut d).await;

            let marker = started_marker.clone();
            let cancel_path = runtime.join("cancel");
            let trigger_task = tokio::spawn(async move {
                while !marker.exists() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                fs::write(&cancel_path, trigger_stamp()).unwrap();
            });
            s.end(&mut d).await;
            trigger_task.await.unwrap();

            assert!(s.state.is_idle());
            assert_eq!(
                outputs.delivered.all(),
                Vec::<String>::new(),
                "cancel during on_stop post-processing must discard the transcript"
            );
        }
    }

    #[tokio::test]
    async fn post_process_global_off_switch_and_per_recording_overrides() {
        if !own_scratch_process(
            "daemon::tests::post_process_global_off_switch_and_per_recording_overrides",
        ) {
            return;
        }
        let dir = TempDir::new().unwrap();
        let out_file = dir.path().join("out.txt");
        let runtime = Config::runtime_dir();
        fs::create_dir_all(&runtime).unwrap();

        let mut cfg = Config::default();
        cfg.vad.enabled = false;
        cfg.output.mode = OutputMode::File;
        cfg.output.file_path = Some(out_file.clone());
        cfg.output.file_mode = FileMode::Overwrite;
        cfg.output.post_process_enabled = false;
        cfg.output.post_process = Some(crate::config::PostProcessConfig {
            command: "sed 's/^/CLEAN:/'".to_string(),
            timeout_ms: 5000,
            ..Default::default()
        });
        cfg.profiles.insert(
            "slack".to_string(),
            crate::config::Profile {
                post_process_command: Some("sed 's/^/SLACK:/'".to_string()),
                post_process_timeout_ms: Some(5000),
                ..Default::default()
            },
        );
        let mut daemon = Daemon::new(cfg, None);

        // 1. Global off disables [output.post_process] without removing config.
        let mut state = State::Transcribing { audio: Vec::new() };
        daemon
            .handle_transcription_result(&mut state, Ok(Ok("hello".to_string())))
            .await;
        assert!(state.is_idle());
        assert_eq!(fs::read_to_string(&out_file).unwrap().trim(), "hello");

        // 2. Global off also disables profile post_process_command.
        fs::write(runtime.join("profile_override"), "slack").unwrap();
        daemon.prepare_for_recording(None);
        let mut state = State::Transcribing { audio: Vec::new() };
        daemon
            .handle_transcription_result(&mut state, Ok(Ok("hello".to_string())))
            .await;
        assert_eq!(fs::read_to_string(&out_file).unwrap().trim(), "hello");

        // 3. Per-recording --post-process re-enables default post-processing for one recording.
        fs::write(runtime.join("post_process_override"), "true").unwrap();
        daemon.prepare_for_recording(None);
        let mut state = State::Transcribing { audio: Vec::new() };
        daemon
            .handle_transcription_result(&mut state, Ok(Ok("hello".to_string())))
            .await;
        assert_eq!(fs::read_to_string(&out_file).unwrap().trim(), "CLEAN:hello");

        // 4. Subsequent recording returns to global off (override does not leak).
        daemon.prepare_for_recording(None);
        let mut state = State::Transcribing { audio: Vec::new() };
        daemon
            .handle_transcription_result(&mut state, Ok(Ok("hello".to_string())))
            .await;
        assert_eq!(fs::read_to_string(&out_file).unwrap().trim(), "hello");

        // 5. Per-recording --post-process + --profile runs profile command.
        fs::write(runtime.join("profile_override"), "slack").unwrap();
        fs::write(runtime.join("post_process_override"), "true").unwrap();
        daemon.prepare_for_recording(None);
        let mut state = State::Transcribing { audio: Vec::new() };
        daemon
            .handle_transcription_result(&mut state, Ok(Ok("hello".to_string())))
            .await;
        assert_eq!(fs::read_to_string(&out_file).unwrap().trim(), "SLACK:hello");

        // 6. When globally enabled, per-recording --no-post-process skips post-processing.
        daemon.config.output.post_process_enabled = true;
        fs::write(runtime.join("post_process_override"), "false").unwrap();
        daemon.prepare_for_recording(None);
        let mut state = State::Transcribing { audio: Vec::new() };
        daemon
            .handle_transcription_result(&mut state, Ok(Ok("hello".to_string())))
            .await;
        assert_eq!(fs::read_to_string(&out_file).unwrap().trim(), "hello");
    }

    #[tokio::test]
    async fn live_cancel_and_skip_during_batch_post_processing_resolve_wait_sidecar() {
        if !own_scratch_process(
            "daemon::tests::live_cancel_and_skip_during_batch_post_processing_resolve_wait_sidecar",
        ) {
            return;
        }
        let dir = TempDir::new().unwrap();
        let out_file = dir.path().join("dictation.txt");
        let sidecar = result_sidecar_path(&out_file);
        let started_marker = dir.path().join("pp_started");
        let runtime = Config::runtime_dir();
        fs::create_dir_all(&runtime).unwrap();

        let make_daemon = |marker: &Path| {
            let mut cfg = Config::default();
            cfg.vad.enabled = false;
            cfg.state_file = Some(dir.path().join("state").display().to_string());
            cfg.output.mode = OutputMode::File;
            cfg.output.file_path = Some(out_file.clone());
            cfg.output.file_mode = FileMode::Overwrite;
            cfg.output.post_process = Some(crate::config::PostProcessConfig {
                command: format!("touch '{}'; sleep 15; sed 's/^/CLEAN:/'", marker.display()),
                timeout_ms: 15_000,
                ..Default::default()
            });
            Daemon::new(cfg, None)
        };

        // 1. Live cancel during post-processing discards transcript, resets to idle,
        // and writes an "empty" sidecar so `--wait` finishes immediately.
        let mut daemon = make_daemon(&started_marker);
        let marker = started_marker.clone();
        let cancel_path = runtime.join("cancel");
        let cancel_task = tokio::spawn(async move {
            while !marker.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            fs::write(&cancel_path, trigger_stamp()).unwrap();
        });

        let mut state = State::Transcribing { audio: Vec::new() };
        let t0 = Instant::now();
        daemon
            .handle_transcription_result(&mut state, Ok(Ok("secret draft".to_string())))
            .await;
        cancel_task.await.unwrap();

        assert!(t0.elapsed() < Duration::from_secs(3));
        assert!(state.is_idle());
        assert_eq!(
            fs::read_to_string(dir.path().join("state")).unwrap().trim(),
            "idle"
        );
        assert!(
            !out_file.exists(),
            "cancelled post-processing must not write transcript"
        );
        let sidecar_body: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&sidecar).unwrap()).unwrap();
        assert_eq!(sidecar_body["status"], "empty");
        assert!(daemon.last_dictation.is_none());

        // 2. Live skip (`record stop --no-post-process`) delivers raw transcript
        // immediately and emits "ok" sidecar to `--wait` callers.
        let _ = fs::remove_file(&started_marker);
        let _ = fs::remove_file(&sidecar);
        let mut daemon = make_daemon(&started_marker);
        let marker = started_marker.clone();
        let skip_path = runtime.join(SKIP_POST_PROCESS_FILE);
        let skip_task = tokio::spawn(async move {
            while !marker.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            fs::write(&skip_path, trigger_stamp()).unwrap();
        });

        let mut state = State::Transcribing { audio: Vec::new() };
        let t0 = Instant::now();
        daemon
            .handle_transcription_result(&mut state, Ok(Ok("raw words".to_string())))
            .await;
        skip_task.await.unwrap();

        assert!(t0.elapsed() < Duration::from_secs(3));
        assert!(state.is_idle());
        assert_eq!(fs::read_to_string(&out_file).unwrap().trim(), "raw words");
        let sidecar_body: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&sidecar).unwrap()).unwrap();
        assert_eq!(sidecar_body["status"], "ok");
    }

    /// #1004: a start sent while the last dictation was being delivered is
    /// only handled once the event loop is free again, after the daemon has
    /// gone idle. It must be ignored like a start handled while busy, not
    /// start a recording late.
    #[test]
    fn a_start_issued_while_busy_is_ignored_once_idle() {
        let config = Config {
            state_file: None,
            ..Default::default()
        };
        let daemon = Daemon::new(config, None);
        let stamp = || trigger_stamp().parse::<u128>().unwrap();

        // Idle since startup: every stamped start is current.
        assert!(!daemon.start_request_predates_idle(Some(stamp())));

        daemon.update_state("recording");
        daemon.update_state("transcribing");
        let sent_during_output = stamp();
        std::thread::sleep(Duration::from_millis(2));
        daemon.update_state("idle");
        assert!(daemon.start_request_predates_idle(Some(sent_during_output)));

        // A repeated idle write must not move the boundary past a start
        // that was sent while idle.
        std::thread::sleep(Duration::from_millis(2));
        let sent_while_idle = stamp();
        std::thread::sleep(Duration::from_millis(2));
        daemon.update_state("idle");
        assert!(!daemon.start_request_predates_idle(Some(sent_while_idle)));

        // A bare SIGUSR1 carries no stamp and keeps working.
        assert!(!daemon.start_request_predates_idle(None));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn returning_to_idle_discards_prefetched_modifier_guard() {
        let _lock = crate::output::modifier_guard::PREFETCH_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::output::modifier_guard::discard_prefetched();

        let config = Config {
            state_file: None,
            ..Default::default()
        };
        let mut daemon = Daemon::new(config, None);
        let mut state = State::Recording {
            started_at: std::time::Instant::now(),
            model_override: None,
        };

        // Simulate an active prefetched keyboard scan when a recording ends
        // without output (cancel, empty/degenerate transcript, error).
        crate::output::modifier_guard::seed_prefetched_for_test(Duration::from_secs(60));
        assert!(crate::output::modifier_guard::has_prefetched());

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(daemon.reset_to_idle(&mut state, output::PostOutputOutcome::Empty));

        assert!(state.is_idle());
        assert!(
            !crate::output::modifier_guard::has_prefetched(),
            "no prefetched keyboard guard may remain open once the daemon is idle"
        );
    }

    fn on_demand_parakeet_daemon() -> Daemon {
        let config = Config {
            engine: TranscriptionEngine::Parakeet,
            parakeet: Some(crate::config::ParakeetConfig {
                on_demand_loading: true,
                ..Default::default()
            }),
            state_file: None,
            ..Default::default()
        };
        Daemon::new(config, None)
    }

    async fn wait_until_model_load_finished(daemon: &Daemon) {
        for _ in 0..500 {
            if daemon
                .model_load_task
                .as_ref()
                .is_some_and(|task| task.is_finished())
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("model load task did not finish");
    }

    /// Eager chunking for an on-demand engine waits while the background load
    /// runs, then takes the loaded model; the daemon keeps no copy of it, so
    /// the model is freed when the recording drops it (#1217).
    #[tokio::test]
    async fn eager_takes_the_on_demand_model_once_it_has_loaded() {
        let mut daemon = on_demand_parakeet_daemon();
        let (release, gate) = std::sync::mpsc::channel::<()>();
        daemon.model_load_task = Some(tokio::task::spawn_blocking(move || {
            gate.recv().unwrap();
            Ok(Arc::new(FixedTranscriber("loaded")) as Arc<dyn Transcriber>)
        }));

        assert!(daemon.ready_on_demand_model(None).await.is_none());
        assert!(
            daemon.model_load_task.is_some(),
            "a running load stays pending"
        );

        release.send(()).unwrap();
        wait_until_model_load_finished(&daemon).await;
        let transcriber = daemon
            .ready_on_demand_model(None)
            .await
            .expect("the finished load is handed to eager chunking");
        assert_eq!(transcriber.transcribe(&[]).unwrap(), "loaded");
        assert!(daemon.model_load_task.is_none());
        assert!(daemon.model_load_error.is_none());
        assert!(daemon.transcriber_preloaded.is_none());
        assert_eq!(Arc::strong_count(&transcriber), 1);
    }

    /// A failed load taken during recording is kept for recording stop to
    /// report, and later polls neither retry nor replace it (#1217).
    #[tokio::test]
    async fn eager_keeps_a_failed_on_demand_load_for_recording_stop() {
        let mut daemon = on_demand_parakeet_daemon();
        daemon.model_load_task = Some(tokio::task::spawn_blocking(|| {
            Err(crate::error::TranscribeError::InitFailed("no model".into()))
        }));
        wait_until_model_load_finished(&daemon).await;

        assert!(daemon.ready_on_demand_model(None).await.is_none());
        assert!(daemon.model_load_task.is_none());
        assert!(matches!(
            &daemon.model_load_error,
            Some(crate::error::TranscribeError::InitFailed(msg)) if msg == "no model"
        ));

        assert!(daemon.ready_on_demand_model(None).await.is_none());
        assert!(daemon.model_load_task.is_none());
        assert!(daemon.model_load_error.is_some());
    }

    /// An eager recording that ends with no text must not keep the model (#1217).
    #[tokio::test]
    async fn an_empty_eager_recording_releases_the_model() {
        let mut daemon = on_demand_parakeet_daemon();
        let transcriber: Arc<dyn Transcriber> = Arc::new(FixedTranscriber(""));
        let weak = Arc::downgrade(&transcriber);
        let mut state = State::EagerRecording {
            started_at: std::time::Instant::now(),
            model_override: None,
            accumulated_audio: Vec::new(),
            chunks_sent: 0,
            chunk_results: Vec::new(),
            tasks_in_flight: 0,
        };

        assert!(daemon
            .finish_eager_recording(&mut state, transcriber)
            .await
            .is_none());
        assert!(daemon.active_transcriber.is_some());
        daemon.release_empty_eager_recording();

        assert!(daemon.active_transcriber.is_none());
        assert!(weak.upgrade().is_none(), "nothing may still hold the model");
    }

    /// A load that panics is kept as a load failure (#1217).
    #[tokio::test]
    async fn eager_keeps_a_panicked_on_demand_load_as_a_failure() {
        let mut daemon = on_demand_parakeet_daemon();
        daemon.model_load_task = Some(tokio::task::spawn_blocking(|| {
            panic!("load blew up");
        }));
        wait_until_model_load_finished(&daemon).await;

        assert!(daemon.ready_on_demand_model(None).await.is_none());
        assert!(matches!(
            &daemon.model_load_error,
            Some(crate::error::TranscribeError::InitFailed(msg)) if msg.contains("panicked")
        ));
    }

    /// `[eager] enabled = true` with `on_demand_loading = true` picks up the
    /// background-loaded model for both non-Whisper engines (Cohere, Parakeet,
    /// GGUF) and Whisper (#1203).
    #[tokio::test]
    async fn select_eager_transcriber_picks_up_on_demand_model_for_cohere_and_whisper() {
        for engine in [
            crate::config::TranscriptionEngine::Cohere,
            crate::config::TranscriptionEngine::Parakeet,
            crate::config::TranscriptionEngine::Whisper,
        ] {
            let mut config = Config {
                engine,
                eager: Some(crate::config::EagerConfig {
                    enabled: true,
                    chunk_secs: 3.0,
                }),
                ..Config::default()
            };
            match engine {
                crate::config::TranscriptionEngine::Cohere => {
                    config.cohere = Some(crate::config::CohereConfig {
                        on_demand_loading: true,
                        ..Default::default()
                    });
                }
                crate::config::TranscriptionEngine::Parakeet => {
                    config.parakeet = Some(crate::config::ParakeetConfig {
                        on_demand_loading: true,
                        ..Default::default()
                    });
                }
                crate::config::TranscriptionEngine::Whisper => {
                    config.whisper.on_demand_loading = true;
                }
                _ => unreachable!(),
            }
            assert!(config.eager_enabled());
            assert!(config.on_demand_loading());

            let mut daemon = Daemon::new(config, None);
            daemon.model_load_task = Some(tokio::task::spawn_blocking(|| {
                Ok(Arc::new(FixedTranscriber("eager-ok")) as Arc<dyn Transcriber>)
            }));
            wait_until_model_load_finished(&daemon).await;

            let selected = daemon
                .select_eager_transcriber(None)
                .await
                .unwrap_or_else(|| panic!("{engine:?} should pick up on-demand eager model"));
            assert_eq!(selected.transcribe(&[]).unwrap(), "eager-ok");
            assert!(daemon.model_load_task.is_none());
        }
    }

    /// Unified `stop_eager_recording` clears `active_transcriber`, aborts
    /// stale chunk tasks, and resets state to Idle when loading fails (#1203).
    #[tokio::test]
    async fn stop_eager_recording_cleans_up_state_and_transcribers_on_error() {
        let mut daemon = on_demand_parakeet_daemon();
        daemon.config.eager = Some(crate::config::EagerConfig {
            enabled: true,
            chunk_secs: 5.0,
        });
        daemon.model_load_error = Some(crate::error::TranscribeError::InitFailed(
            "simulated failure".into(),
        ));
        daemon.active_transcriber = Some(Arc::new(FixedTranscriber("stale")));
        daemon.eager_chunk_tasks.push((
            0,
            tokio::task::spawn_blocking(|| {
                std::thread::sleep(Duration::from_secs(10));
                Ok(String::new())
            }),
        ));

        let mut state = State::EagerRecording {
            started_at: std::time::Instant::now(),
            model_override: None,
            accumulated_audio: Vec::new(),
            chunks_sent: 0,
            chunk_results: Vec::new(),
            tasks_in_flight: 1,
        };
        let mut audio_capture: Option<Box<dyn AudioCapture>> = None;
        let mut eager_transcriber: Option<Arc<dyn Transcriber>> = None;

        daemon
            .stop_eager_recording(&mut state, &mut audio_capture, &mut eager_transcriber, None)
            .await;

        assert!(state.is_idle(), "error stop must reset state to idle");
        assert!(
            daemon.active_transcriber.is_none(),
            "error stop must release active_transcriber"
        );
        assert!(
            daemon.eager_chunk_tasks.is_empty(),
            "error stop must drain chunk tasks"
        );
        assert!(eager_transcriber.is_none());
    }

    #[test]
    fn count_words_counts_whitespace_separated_words() {
        assert_eq!(count_words("hello world"), 2);
        assert_eq!(count_words("  hello   world  "), 2);
        assert_eq!(count_words("don't stop, keep going"), 4);
        assert_eq!(count_words(""), 0);
        assert_eq!(count_words("   "), 0);
    }

    /// Appends every string it is asked to type, so a test can see text
    /// typed twice (the daemon's other `RecordingOutput` keeps only the
    /// last string).
    struct AppendingOutput(Arc<std::sync::Mutex<Vec<String>>>);

    #[async_trait::async_trait]
    impl TextOutput for AppendingOutput {
        async fn output(&self, text: &str) -> std::result::Result<(), crate::error::OutputError> {
            self.0.lock().unwrap().push(text.to_string());
            Ok(())
        }
        async fn is_available(&self) -> bool {
            true
        }
        fn name(&self) -> &'static str {
            "appending"
        }
    }

    /// #498: a toggle-mode streaming dictation that runs into
    /// `max_duration_secs` was reported to type everything it had already
    /// typed a second time. Replays the run loop's timeout branch for a
    /// streaming session (minus its desktop notification) between the
    /// segments a backend typed live, a trailing Final from the backend's
    /// flush and its `Ended`, and checks each segment reaches the output
    /// exactly once and no batch transcription starts behind it.
    #[tokio::test]
    async fn streaming_hard_cap_types_each_segment_once() {
        let scratch = TempDir::new().unwrap();
        if !crate::test_support::own_process(
            "daemon::tests::streaming_hard_cap_types_each_segment_once",
            |child| {
                child
                    .env("HOME", scratch.path())
                    .env("XDG_RUNTIME_DIR", scratch.path().join("runtime"))
                    .env("XDG_STATE_HOME", scratch.path().join("state"))
                    .env("XDG_CONFIG_HOME", scratch.path().join("config"))
                    .env("XDG_DATA_HOME", scratch.path().join("data"))
                    .env_remove("DBUS_SESSION_BUS_ADDRESS")
                    .env_remove("WAYLAND_DISPLAY")
                    .env_remove("DISPLAY");
            },
        ) {
            return;
        }

        let batch_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let fake = Arc::new(FakeStreamingTranscriber {
            mode: FakeStreamingMode::NeverEndsAfterStop,
            recovered_text: "must not be used",
            batch_calls: batch_calls.clone(),
        });
        let config = Config {
            engine: TranscriptionEngine::Soniox,
            audio: crate::config::AudioConfig {
                max_duration_secs: 60,
                feedback: crate::config::AudioFeedbackConfig {
                    enabled: false,
                    ..Default::default()
                },
                ..Default::default()
            },
            vad: crate::config::VadConfig {
                enabled: false,
                ..Default::default()
            },
            state_file: None,
            output: crate::config::OutputConfig {
                mode: OutputMode::Type,
                fallback_to_clipboard: false,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut daemon = Daemon::new(config, None);
        daemon.transcriber_preloaded = Some(fake.clone());

        let (samples_tx, samples_rx) = tokio::sync::mpsc::channel(1);
        let mut streaming_handle = Some(fake.start_stream(samples_rx).unwrap());
        let mut state = State::Streaming {
            // Past the cap, as the run loop sees it when the branch fires.
            started_at: Instant::now() - Duration::from_secs(65),
            model_override: None,
            partial_buffer: String::new(),
            finalized_text: String::new(),
            typed_chars: 0,
            file_output_path: None,
        };
        let typed = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut streaming_chain: Option<Vec<Box<dyn TextOutput>>> =
            Some(vec![Box::new(AppendingOutput(typed.clone()))]);
        let mut streaming_session = Some(StreamingSession::new(0));
        let mut capture: Option<Box<dyn AudioCapture>> =
            Some(Box::new(FakeCapture(Some(recovery_samples()))));

        // What the event pump's Final arm does for each live segment.
        let live = ["First segment. ", "Second segment. ", "Third segment. "];
        for text in live {
            daemon
                .commit_live_test_segment(&mut streaming_session, &streaming_chain, text)
                .await;
        }

        // The run loop's timeout branch for a streaming session.
        assert!(state
            .recording_duration()
            .is_some_and(|d| d > Duration::from_secs(60)));
        daemon.osd_limit_reached = true;
        daemon.end_external_session(state.is_recording()).await;
        assert!(state.is_streaming());
        daemon
            .request_streaming_stop(&mut capture, &mut streaming_chain, false)
            .await;
        assert!(capture.is_none(), "the cap closes the microphone");
        assert!(
            streaming_chain.is_some(),
            "the cap keeps the typing surface for the backend's tail"
        );
        drop(samples_tx);

        // The backend's flush of the audio it still held, then Ended.
        daemon
            .commit_live_test_segment(&mut streaming_session, &streaming_chain, "Tail.")
            .await;
        daemon
            .end_streaming(
                &mut state,
                &mut capture,
                &mut streaming_handle,
                &mut streaming_session,
                &mut streaming_chain,
                StreamingEndReason::Completed,
            )
            .await;

        assert!(state.is_idle());
        assert!(
            daemon.transcription_task.is_none(),
            "a capped streaming session must not start batch transcription"
        );
        assert_eq!(batch_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        let typed = typed.lock().unwrap().join("");
        assert_eq!(
            typed, "First segment. Second segment. Third segment. Tail.",
            "each streamed segment must be typed exactly once"
        );
    }

    #[test]
    fn streaming_vad_is_opt_in_and_gated_off_for_eager_and_disabled_vad() {
        let mut cfg = Config::default();
        cfg.vad.enabled = true;
        cfg.vad.backend = crate::config::VadBackend::Energy;
        cfg.vad.streaming_check = false;
        let mut daemon = Daemon::new(cfg, None);
        assert!(
            !daemon.should_use_streaming_vad(),
            "off by default when streaming_check = false"
        );

        daemon.config.vad.streaming_check = true;
        assert!(daemon.should_use_streaming_vad());
        assert!(
            daemon
                .vad
                .as_ref()
                .and_then(|v| v.start_streaming_session())
                .is_none(),
            "Energy VAD must not spawn an incremental Silero session"
        );

        daemon.config.whisper.eager_processing = true;
        assert!(
            !daemon.should_use_streaming_vad(),
            "eager processing must not start incremental batch VAD"
        );

        daemon.config.whisper.eager_processing = false;
        daemon.config.vad.enabled = false;
        assert!(
            !daemon.should_use_streaming_vad(),
            "disabled VAD must not start incremental VAD"
        );
    }

    /// #1203: a short sliding-window streaming utterance (< 2.5s) where no
    /// 2-tick prefix stabilized before stop still drains `final_flush`'s Final
    /// event cleanly when stopped via `request_streaming_stop`.
    #[tokio::test]
    async fn short_sliding_window_utterance_drains_final_flush_on_stop() {
        struct ShortReplyTranscriber;
        impl Transcriber for ShortReplyTranscriber {
            fn transcribe(
                &self,
                _samples: &[f32],
            ) -> std::result::Result<String, crate::error::TranscribeError> {
                Ok("okay".to_string())
            }
        }

        let dir = TempDir::new().unwrap();
        let mut sw_cfg = crate::transcribe::SlidingWindowConfig {
            interval_s: 5.0, // Never ticks before stop; simulates < 2.5s utterance with 0 stabilized partials.
            min_audio_s: 1.0,
            type_partials: true,
            filter_whisper_hallucinations: false,
            ..Default::default()
        };
        sw_cfg.min_speech_rms = 0.004;
        let engine: Arc<dyn Transcriber> =
            Arc::new(crate::transcribe::SlidingWindowStreamingTranscriber::new(
                Arc::new(ShortReplyTranscriber),
                sw_cfg,
            ));
        let mut daemon = recovery_test_daemon(engine.clone(), &dir.path().join("out.txt"));
        let mut state = non_file_streaming_state();
        let (samples_tx, samples_rx) = tokio::sync::mpsc::channel::<Vec<f32>>(8);
        let mut handle = Some(
            engine
                .as_streaming()
                .unwrap()
                .start_stream(samples_rx)
                .unwrap(),
        );
        let typed = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut chain: Option<Vec<Box<dyn TextOutput>>> =
            Some(vec![Box::new(AppendingOutput(typed.clone()))]);
        let mut session = Some(StreamingSession::new(0));
        // 1.5s of loud audio (below 2 ticks) — no partial emitted before stop.
        let loud: Vec<f32> = (0..24_000)
            .map(|i| if i % 2 == 0 { 0.05 } else { -0.05 })
            .collect();
        samples_tx.send(loud).await.unwrap();

        // Stop (toggle style, chain kept): drop audio sender to trigger EOF.
        daemon
            .request_streaming_stop(&mut None, &mut chain, false)
            .await;
        drop(samples_tx);

        while let Some(ev) = handle.as_mut().unwrap().events.recv().await {
            let ended = matches!(ev, StreamingEvent::Ended);
            daemon
                .handle_streaming_event(
                    Some(ev),
                    &mut state,
                    &mut None,
                    &mut handle,
                    &mut session,
                    &mut chain,
                )
                .await;
            if ended {
                break;
            }
        }

        assert!(state.is_idle());
        assert_eq!(typed.lock().unwrap().join(""), "okay");
    }

    /// `unload_after_idle_secs = 0` (the default) never unloads resident models (#940).
    #[test]
    fn idle_unload_disabled_by_default_is_noop() {
        let config = Config {
            engine: crate::config::TranscriptionEngine::Parakeet,
            ..Config::default()
        };
        assert_eq!(config.unload_after_idle_secs(), 0);
        let mut daemon = Daemon::new(config, None);
        let resident: Arc<dyn Transcriber> = Arc::new(FixedTranscriber("warm"));
        daemon.transcriber_preloaded = Some(resident.clone());

        let later = daemon.last_activity_at + Duration::from_secs(3600);
        assert!(!daemon.maybe_unload_idle_models_at(&State::Idle, later));
        assert!(daemon.transcriber_preloaded.is_some());
    }

    /// Idle unload must never fire while dictating, streaming, transcribing,
    /// outputting, or while a meeting is active (#940).
    #[tokio::test]
    async fn idle_unload_skips_while_busy_or_in_meeting() {
        let mut config = Config {
            engine: crate::config::TranscriptionEngine::Parakeet,
            ..Config::default()
        };
        config.inference.unload_after_idle_secs = 60;
        let mut daemon = Daemon::new(config, None);
        daemon.transcriber_preloaded = Some(Arc::new(FixedTranscriber("warm")));

        let after_timeout = daemon.last_activity_at + Duration::from_secs(120);

        let busy_states = [
            State::Recording {
                started_at: Instant::now(),
                model_override: None,
            },
            State::EagerRecording {
                started_at: Instant::now(),
                model_override: None,
                accumulated_audio: Vec::new(),
                chunks_sent: 0,
                chunk_results: Vec::new(),
                tasks_in_flight: 0,
            },
            non_file_streaming_state(),
            State::Transcribing { audio: Vec::new() },
            State::Outputting {
                text: "hi".to_string(),
            },
        ];
        for busy in &busy_states {
            assert!(
                !daemon.maybe_unload_idle_models_at(busy, after_timeout),
                "must not unload during {busy}"
            );
            assert!(daemon.transcriber_preloaded.is_some());
        }

        // In-flight transcription task while state is Idle must also block unload.
        daemon.transcription_task = Some(tokio::spawn(async { Ok(String::new()) }));
        assert!(!daemon.maybe_unload_idle_models_at(&State::Idle, after_timeout));
        assert!(daemon.transcriber_preloaded.is_some());
        daemon.transcription_task.take().unwrap().abort();

        // Active meeting daemon must block unload even while dictation state is Idle.
        let meeting_dir = TempDir::new().unwrap();
        let (tx, _rx) = meeting::event_channel();
        let mut running = MeetingDaemon::for_test(
            crash_meeting_config(meeting_dir.path()),
            Arc::new(FixedTranscriber("")),
            None,
            tx,
        );
        running.start(Some("Sync".to_string()), None).await.unwrap();
        let worker = MeetingWorker::spawn(running).map_err(|f| f.0).unwrap();
        daemon.meeting_daemon = Some(worker);
        assert!(!daemon.maybe_unload_idle_models_at(&State::Idle, after_timeout));
        assert!(daemon.transcriber_preloaded.is_some());
        daemon.meeting_daemon = None;

        // Before the idle threshold elapses, stay loaded.
        let too_early = daemon.last_activity_at + Duration::from_secs(59);
        assert!(!daemon.maybe_unload_idle_models_at(&State::Idle, too_early));
        assert!(daemon.transcriber_preloaded.is_some());

        // Once completely idle past the threshold, unload succeeds.
        assert!(daemon.maybe_unload_idle_models_at(&State::Idle, after_timeout));
        assert!(daemon.transcriber_preloaded.is_none());
    }

    /// Idle unload drops resident local models (both `transcriber_preloaded`
    /// and `model_manager`) once elapsed, is a no-op once empty, and never
    /// drops cloud clients (#940).
    #[test]
    fn idle_unload_drops_local_models_and_skips_cloud() {
        // Local Whisper in ModelManager
        let mut whisper_cfg = Config::default();
        whisper_cfg.inference.unload_after_idle_secs = 30;
        let mut whisper_daemon = Daemon::new(whisper_cfg.clone(), None);
        let mut mm = ModelManager::for_config(&whisper_cfg, None);
        let whisper_model: Arc<dyn Transcriber> = Arc::new(FixedTranscriber("w"));
        let whisper_weak = Arc::downgrade(&whisper_model);
        mm.insert_loaded_model_for_test("base.en", whisper_model, true);
        whisper_daemon.model_manager = Some(mm);

        let after = whisper_daemon.last_activity_at + Duration::from_secs(30);
        assert!(whisper_daemon.maybe_unload_idle_models_at(&State::Idle, after));
        assert!(!whisper_daemon
            .model_manager
            .as_ref()
            .unwrap()
            .has_loaded_models());
        assert!(
            whisper_weak.upgrade().is_none(),
            "local Whisper model must be dropped"
        );
        assert!(
            !whisper_daemon.maybe_unload_idle_models_at(&State::Idle, after),
            "second tick after unload is a no-op"
        );

        // Cloud engine (Deepgram): never dropped by idle local model unload
        let mut cloud_cfg = Config {
            engine: crate::config::TranscriptionEngine::Deepgram,
            ..Config::default()
        };
        cloud_cfg.inference.unload_after_idle_secs = 30;
        let mut cloud_daemon = Daemon::new(cloud_cfg, None);
        cloud_daemon.transcriber_preloaded = Some(Arc::new(FixedTranscriber("cloud")));
        let after_cloud = cloud_daemon.last_activity_at + Duration::from_secs(120);
        assert!(!cloud_daemon.maybe_unload_idle_models_at(&State::Idle, after_cloud));
        assert!(cloud_daemon.transcriber_preloaded.is_some());
    }

    /// After an idle unload, the next recording lazily reloads both batch
    /// Whisper (re-adopting into `ModelManager`) and streaming engines (keeping
    /// streaming mode active in `try_start_streaming`) (#940).
    #[tokio::test]
    async fn idle_unload_reloads_cleanly_for_batch_and_streaming() {
        // 1. Streaming Cohere: unload while idle, then reload on next recording
        //    while preserving streaming mode.
        let mut stream_cfg = Config {
            engine: crate::config::TranscriptionEngine::Cohere,
            cohere: Some(crate::config::CohereConfig {
                streaming: true,
                ..Default::default()
            }),
            ..Config::default()
        };
        stream_cfg.inference.unload_after_idle_secs = 60;
        assert!(stream_cfg.streaming_enabled());

        let mut daemon = Daemon::new(stream_cfg, None);
        let initial: Arc<dyn Transcriber> =
            Arc::new(crate::transcribe::SlidingWindowStreamingTranscriber::new(
                Arc::new(FixedTranscriber("first")),
                crate::transcribe::SlidingWindowConfig {
                    filter_whisper_hallucinations: false,
                    ..Default::default()
                },
            ));
        let initial_weak = Arc::downgrade(&initial);
        daemon.transcriber_preloaded = Some(initial);

        let after_idle = daemon.last_activity_at + Duration::from_secs(61);
        assert!(daemon.maybe_unload_idle_models_at(&State::Idle, after_idle));
        assert!(daemon.transcriber_preloaded.is_none());
        assert!(
            initial_weak.upgrade().is_none(),
            "resident streaming model must be freed on idle unload"
        );

        // Next recording: background reload finishes and try_start_streaming
        // adopts it back into `transcriber_preloaded` and starts streaming.
        let reloaded: Arc<dyn Transcriber> =
            Arc::new(crate::transcribe::SlidingWindowStreamingTranscriber::new(
                Arc::new(FixedTranscriber("reloaded")),
                crate::transcribe::SlidingWindowConfig {
                    filter_whisper_hallucinations: false,
                    ..Default::default()
                },
            ));
        let reloaded_for_task = reloaded.clone();
        daemon.model_load_task = Some(tokio::task::spawn_blocking(move || Ok(reloaded_for_task)));
        daemon.history_test_capture = Some(Box::new(FakeCapture(Some(vec![0.0; 1600]))));
        let typed = Arc::new(std::sync::Mutex::new(Vec::new()));
        daemon.history_test_streaming_chain = Some(vec![Box::new(AppendingOutput(typed.clone()))]);

        let mut state = State::Idle;
        let mut capture: Option<Box<dyn AudioCapture>> = None;
        let mut handle: Option<StreamHandle> = None;
        let mut session: Option<StreamingSession> = None;
        let mut chain: Option<Vec<Box<dyn TextOutput>>> = None;

        assert!(
            daemon
                .try_start_streaming(
                    &mut state,
                    &mut capture,
                    &mut handle,
                    &mut session,
                    &mut chain,
                    None,
                    false,
                )
                .await,
            "streaming must be preserved after idle unload"
        );
        assert!(state.is_streaming());
        assert!(
            daemon
                .transcriber_preloaded
                .as_ref()
                .is_some_and(|t| Arc::ptr_eq(t, &reloaded)),
            "reloaded streaming transcriber must be cached back into transcriber_preloaded"
        );
        if let Some(h) = handle.take() {
            let _ = h.cancel.send(());
            h.task.abort();
        }
        if let Some(mut c) = capture.take() {
            let _ = c.stop().await;
        }

        // 2. Batch local Whisper: unloaded from ModelManager, background reload
        //    adopts back into ModelManager on get_transcriber_for_recording.
        let mut whisper_cfg = Config::default();
        whisper_cfg.inference.unload_after_idle_secs = 60;
        let mut whisper_daemon = Daemon::new(whisper_cfg.clone(), None);
        whisper_daemon.model_manager = Some(ModelManager::for_config(&whisper_cfg, None));
        let reloaded_whisper: Arc<dyn Transcriber> = Arc::new(FixedTranscriber("whisper-reloaded"));
        let reloaded_whisper_task = reloaded_whisper.clone();
        whisper_daemon.model_load_target = Some(whisper_cfg.whisper.model.clone());
        whisper_daemon.model_load_task = Some(tokio::task::spawn_blocking(move || {
            Ok(reloaded_whisper_task)
        }));

        let got = whisper_daemon
            .get_transcriber_for_recording(None)
            .await
            .expect("reloaded whisper transcriber should be returned");
        assert!(Arc::ptr_eq(&got, &reloaded_whisper));
        assert!(
            whisper_daemon
                .model_manager
                .as_ref()
                .unwrap()
                .is_model_loaded(None),
            "reloaded whisper model must be adopted back into ModelManager"
        );
    }

    impl Daemon {
        /// The event pump's `Final` arm for a session that types live.
        async fn commit_live_test_segment(
            &self,
            session: &mut Option<StreamingSession>,
            chain: &Option<Vec<Box<dyn TextOutput>>>,
            text: &str,
        ) {
            let session = session.as_mut().unwrap();
            match chain.as_ref() {
                Some(chain) => session
                    .commit_segment(chain, text, Some((&self.text_processor, None)), None, None)
                    .await
                    .unwrap(),
                None => session.commit_segment_silent(text),
            }
        }
    }

    #[test]
    fn streaming_capture_retention_selects_channel_only_when_nothing_needs_pcm() {
        // Default config has streaming_recovery enabled by default -> Retain.
        let default_cfg = Config::default();
        assert_eq!(
            streaming_capture_retention(&default_cfg, false),
            audio::CaptureRetention::Retain
        );

        // Explicit streaming_recovery enabled -> Retain.
        let recovery_on = Config {
            streaming_recovery: Some(crate::config::StreamingRecoveryConfig {
                enabled: true,
                stop_timeout_secs: 30,
            }),
            ..Default::default()
        };
        assert_eq!(
            streaming_capture_retention(&recovery_on, false),
            audio::CaptureRetention::Retain
        );

        // streaming_recovery disabled, streaming_final_pass enabled -> Retain
        // (both OnStop and Live stay conservative).
        let mut final_pass_on = Config {
            streaming_recovery: Some(crate::config::StreamingRecoveryConfig {
                enabled: false,
                stop_timeout_secs: 30,
            }),
            ..Default::default()
        };
        final_pass_on.output.streaming_final_pass = true;
        final_pass_on.output.streaming_commit = crate::config::StreamingCommit::OnStop;
        assert_eq!(
            streaming_capture_retention(&final_pass_on, false),
            audio::CaptureRetention::Retain
        );
        final_pass_on.output.streaming_commit = crate::config::StreamingCommit::Live;
        assert_eq!(
            streaming_capture_retention(&final_pass_on, false),
            audio::CaptureRetention::Retain
        );

        // Both off, but an explicit caller-level buffer consumer needs PCM -> Retain.
        let mut both_off = Config {
            streaming_recovery: Some(crate::config::StreamingRecoveryConfig {
                enabled: false,
                stop_timeout_secs: 30,
            }),
            ..Default::default()
        };
        both_off.output.streaming_final_pass = false;
        assert_eq!(
            streaming_capture_retention(&both_off, true),
            audio::CaptureRetention::Retain
        );

        // Neither recovery, nor final pass, nor any caller consumer needs PCM -> ChannelOnly.
        assert_eq!(
            streaming_capture_retention(&both_off, false),
            audio::CaptureRetention::ChannelOnly
        );
    }

    #[tokio::test]
    async fn stop_streaming_capture_uses_captured_sample_count_when_channel_only() {
        struct ChannelOnlyFakeCapture {
            delivered_samples: u64,
        }

        #[async_trait::async_trait]
        impl AudioCapture for ChannelOnlyFakeCapture {
            async fn start(
                &mut self,
            ) -> std::result::Result<tokio::sync::mpsc::Receiver<Vec<f32>>, crate::error::AudioError>
            {
                let (_tx, rx) = tokio::sync::mpsc::channel(1);
                Ok(rx)
            }

            async fn stop(&mut self) -> std::result::Result<Vec<f32>, crate::error::AudioError> {
                Ok(Vec::new())
            }

            async fn get_samples(&mut self) -> Vec<f32> {
                Vec::new()
            }

            fn captured_samples(&self) -> Option<u64> {
                Some(self.delivered_samples)
            }
        }

        let dir = TempDir::new().unwrap();
        let mut daemon = history_daemon(dir.path());
        daemon.history_begin(&State::Streaming {
            started_at: Instant::now(),
            model_override: None,
            partial_buffer: String::new(),
            finalized_text: String::new(),
            typed_chars: 0,
            file_output_path: None,
        });

        let mut capture: Option<Box<dyn AudioCapture>> = Some(Box::new(ChannelOnlyFakeCapture {
            delivered_samples: 32_000, // 2.0 seconds at 16 kHz
        }));
        daemon.stop_streaming_capture(&mut capture).await;

        assert!(capture.is_none());
        assert!(daemon.streaming_recovery_audio.is_empty());
        let pending = daemon.history_take().expect("history pending entry");
        assert_eq!(pending.entry.audio_ms, 2_000);
    }

    struct WarmTestCapture {
        next_samples: Vec<f32>,
        pre_roll: Vec<f32>,
        parked: Arc<std::sync::atomic::AtomicUsize>,
        resumed: Arc<std::sync::atomic::AtomicUsize>,
        stopped: Arc<std::sync::atomic::AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl AudioCapture for WarmTestCapture {
        async fn start(
            &mut self,
        ) -> std::result::Result<tokio::sync::mpsc::Receiver<Vec<f32>>, crate::error::AudioError>
        {
            let (_tx, rx) = tokio::sync::mpsc::channel(4);
            Ok(rx)
        }

        async fn stop(&mut self) -> std::result::Result<Vec<f32>, crate::error::AudioError> {
            self.stopped
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(std::mem::take(&mut self.next_samples))
        }

        async fn get_samples(&mut self) -> Vec<f32> {
            Vec::new()
        }

        async fn park_warm(
            &mut self,
            _pre_roll_ms: u32,
        ) -> std::result::Result<(Vec<f32>, bool), crate::error::AudioError> {
            self.parked
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok((std::mem::take(&mut self.next_samples), true))
        }

        async fn resume_warm(
            &mut self,
            _retention: audio::CaptureRetention,
        ) -> std::result::Result<audio::WarmResume, crate::error::AudioError> {
            self.resumed
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let (tx, rx) = tokio::sync::mpsc::channel(8);
            let _ = tx.try_send(vec![0.42; 160]);
            Ok(audio::WarmResume {
                chunk_rx: rx,
                pre_roll: self.pre_roll.clone(),
            })
        }
    }

    #[tokio::test]
    async fn warm_mic_reuses_stream_and_excludes_pre_roll_from_too_short_guard() {
        let mut config = Config::default();
        config.audio.warm_mic_secs = 30;
        config.audio.pre_roll_ms = 250;
        config.audio.feedback.enabled = false;
        config.state_file = None;
        let mut daemon = Daemon::new(config, None);

        let parked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let resumed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let stopped = Arc::new(std::sync::atomic::AtomicUsize::new(0));

        // 250 ms pre-roll (4000 samples) + only 100 ms live audio (1600 samples) = 5600 samples.
        // Total is 0.35s (> 0.3s), but live duration is 0.10s (< 0.3s), so it MUST be rejected!
        let pre_roll = vec![0.1_f32; 4_000];
        let mut take2_samples = pre_roll.clone();
        take2_samples.extend(vec![0.2_f32; 1_600]);

        let capture: Box<dyn AudioCapture> = Box::new(WarmTestCapture {
            next_samples: vec![0.3_f32; 8_000],
            pre_roll: pre_roll.clone(),
            parked: parked.clone(),
            resumed: resumed.clone(),
            stopped: stopped.clone(),
        });

        // Finishing take 1 parks the stream warm instead of stopping it.
        let take1 = daemon.finish_capture(capture, true).await.unwrap();
        assert_eq!(take1.len(), 8_000);
        assert_eq!(parked.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(stopped.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(daemon.warm_capture.is_some());

        // Take 2 reuses the warm stream and records its pre-roll length.
        let capture2 = daemon.start_recording_capture(false).await.unwrap();
        assert_eq!(resumed.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(daemon.current_take_pre_roll_samples, 4_000);
        assert!(daemon.warm_capture.is_none());
        drop(capture2);

        // Now simulate stopping take 2 with 4000 pre-roll + 1600 live samples.
        let mut state = State::Recording {
            started_at: Instant::now(),
            model_override: None,
        };
        let mut take2_capture: Option<Box<dyn AudioCapture>> = Some(Box::new(WarmTestCapture {
            next_samples: take2_samples,
            pre_roll,
            parked: parked.clone(),
            resumed: resumed.clone(),
            stopped: stopped.clone(),
        }));
        let started = daemon
            .start_transcription_task(&mut state, &mut take2_capture, None)
            .await;
        assert!(
            !started,
            "pre-roll must not satisfy the 0.3s minimum recording duration guard"
        );
        assert!(state.is_idle());
        assert_eq!(parked.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[test]
    fn failed_recording_audio_strips_warm_pre_roll_prefix() {
        let mut daemon = Daemon::new(Config::default(), None);
        let mut audio = vec![-0.5_f32; 4_000];
        audio.extend(vec![0.25_f32; 16_000]);
        let state = State::Transcribing { audio };

        // Cold start (pre_roll = 0) keeps the whole buffer.
        daemon.transcribing_pre_roll_samples = 0;
        assert_eq!(daemon.failed_recording_audio(&state).unwrap().len(), 20_000);

        // Warm start strips the leading 4000 pre-roll samples.
        daemon.transcribing_pre_roll_samples = 4_000;
        let stripped = daemon.failed_recording_audio(&state).unwrap();
        assert_eq!(stripped.len(), 16_000);
        assert!(stripped.iter().all(|&s| s == 0.25));

        // Pure pre-roll yields None so no pre-roll-only WAV is saved.
        daemon.transcribing_pre_roll_samples = 20_000;
        assert!(daemon.failed_recording_audio(&state).is_none());
    }

    #[tokio::test]
    async fn warm_mic_tears_down_on_device_change_expiry_and_explicit_teardown() {
        let mut config = Config::default();
        config.audio.warm_mic_secs = 30;
        let mut daemon = Daemon::new(config, None);

        let make_warm = |stopped: Arc<std::sync::atomic::AtomicUsize>,
                         expires_at: tokio::time::Instant| {
            audio::pre_roll::WarmCapture {
                capture: Box::new(WarmTestCapture {
                    next_samples: Vec::new(),
                    pre_roll: Vec::new(),
                    parked: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                    resumed: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                    stopped,
                }),
                device: "default".to_string(),
                sample_rate: 16_000,
                expires_at,
            }
        };

        // 1. Device change invalidates and closes the warm stream.
        let stopped = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        daemon.warm_capture = Some(make_warm(
            stopped.clone(),
            tokio::time::Instant::now() + Duration::from_secs(30),
        ));
        daemon.config.audio.device = "hw:1".to_string();
        assert!(daemon
            .try_take_warm_capture(audio::CaptureRetention::Retain)
            .await
            .is_none());
        assert_eq!(stopped.load(std::sync::atomic::Ordering::SeqCst), 1);

        // 2. Expired window invalidates and closes the warm stream.
        daemon.config.audio.device = "default".to_string();
        let stopped = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        daemon.warm_capture = Some(make_warm(
            stopped.clone(),
            tokio::time::Instant::now() - Duration::from_secs(1),
        ));
        assert!(daemon
            .try_take_warm_capture(audio::CaptureRetention::Retain)
            .await
            .is_none());
        assert_eq!(stopped.load(std::sync::atomic::Ordering::SeqCst), 1);

        // 3. Explicit teardown (meeting start / shutdown / timer) closes it.
        let stopped = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        daemon.warm_capture = Some(make_warm(
            stopped.clone(),
            tokio::time::Instant::now() + Duration::from_secs(30),
        ));
        daemon.teardown_warm_capture("meeting started").await;
        assert!(daemon.warm_capture.is_none());
        assert_eq!(stopped.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn warm_mic_streaming_resume_delivers_pre_roll_ahead_of_live_audio() {
        let mut config = Config::default();
        config.audio.warm_mic_secs = 30;
        config.audio.pre_roll_ms = 250;
        config.audio.dead_input.enabled = false;
        let mut daemon = Daemon::new(config, None);

        let pre_roll = vec![0.11_f32; 2_000]; // splits into 1600 + 400 chunks
        daemon.warm_capture = Some(audio::pre_roll::WarmCapture {
            capture: Box::new(WarmTestCapture {
                next_samples: Vec::new(),
                pre_roll: pre_roll.clone(),
                parked: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                resumed: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                stopped: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            }),
            device: "default".to_string(),
            sample_rate: 16_000,
            expires_at: tokio::time::Instant::now() + Duration::from_secs(30),
        });

        let (_capture, mut streaming_rx) = daemon.start_streaming_capture(false).await.unwrap();
        assert_eq!(daemon.current_take_pre_roll_samples, 2_000);

        let first = streaming_rx.recv().await.unwrap();
        let second = streaming_rx.recv().await.unwrap();
        let third = streaming_rx.recv().await.unwrap();
        assert_eq!(first, vec![0.11_f32; 1_600]);
        assert_eq!(second, vec![0.11_f32; 400]);
        assert_eq!(third, vec![0.42_f32; 160]);
    }

    mod cancel_recovery_tests {
        use super::*;
        use crate::config::Profile;

        fn in_scratch_runtime(test: &str) -> bool {
            own_scratch_process(&format!("daemon::tests::cancel_recovery_tests::{test}"))
        }

        struct FixedTranscriber(&'static str);

        impl Transcriber for FixedTranscriber {
            fn transcribe(
                &self,
                _samples: &[f32],
            ) -> std::result::Result<String, crate::error::TranscribeError> {
                Ok(self.0.to_string())
            }
        }

        fn speech_tone(secs: f32) -> Vec<f32> {
            let len = (secs * 16_000.0) as usize;
            (0..len)
                .map(|i| 0.25 * (i as f32 * std::f32::consts::TAU * 440.0 / 16_000.0).sin())
                .collect()
        }

        fn base_daemon(default_out: &Path, text: &'static str) -> Daemon {
            let mut config = Config {
                engine: TranscriptionEngine::Parakeet,
                state_file: None,
                ..Default::default()
            };
            config.audio.feedback.enabled = false;
            config.output.mode = OutputMode::File;
            config.output.file_path = Some(default_out.to_path_buf());
            config.output.fallback_to_clipboard = false;
            config.profiles.insert(
                "notes".to_string(),
                Profile {
                    post_process_command: Some("sed 's/^/NOTES:/'".to_string()),
                    post_process_timeout_ms: Some(5000),
                    ..Default::default()
                },
            );
            let mut daemon = Daemon::new(config, None);
            daemon.transcriber_preloaded = Some(Arc::new(FixedTranscriber(text)));
            daemon
        }

        #[tokio::test]
        async fn cancel_and_recover_restores_profile_file_override_and_clears_buffer() {
            if !in_scratch_runtime(
                "cancel_and_recover_restores_profile_file_override_and_clears_buffer",
            ) {
                return;
            }
            let dir = TempDir::new().unwrap();
            fs::create_dir_all(Config::runtime_dir()).unwrap();
            let default_out = dir.path().join("default.txt");
            let override_out = dir.path().join("override.txt");
            let mut daemon = base_daemon(&default_out, "hello recovered");

            // Simulate a take started with --profile notes and --file=<override_out>.
            daemon.recording_profile = Some("notes".to_string());
            fs::write(
                Config::runtime_dir().join("output_mode_override"),
                format!("file:{}", override_out.display()),
            )
            .unwrap();
            daemon.pinned_start_window = Some(output::focus::PinnedWindow::X11 {
                window_id: 42,
                name: None,
            });

            let mut state = State::Recording {
                started_at: Instant::now(),
                model_override: None,
            };
            let mut capture: Option<Box<dyn AudioCapture>> =
                Some(Box::new(FakeCapture(Some(speech_tone(2.5)))));
            let mut streaming_handle = None;
            let mut streaming_session = None;
            let mut streaming_chain = None;
            let mut eager_transcriber = None;

            daemon
                .cancel_requested_session(
                    &mut state,
                    &mut capture,
                    &mut streaming_handle,
                    &mut streaming_session,
                    &mut streaming_chain,
                    &mut eager_transcriber,
                )
                .await;

            assert!(state.is_idle());
            assert!(daemon.cancelled_take.is_occupied());
            // Runtime override file was cleaned up on cancel (nothing left on disk).
            assert!(!Config::runtime_dir().join("output_mode_override").exists());

            // Recover the cancelled take.
            fs::write(Config::runtime_dir().join(RECOVER_TRIGGER_FILE), "1").unwrap();
            daemon.recover_cancelled_take(&mut state).await;
            assert!(!Config::runtime_dir().join(RECOVER_TRIGGER_FILE).exists());
            assert!(matches!(state, State::Transcribing { .. }));
            assert_eq!(daemon.recording_profile.as_deref(), Some("notes"));
            assert!(daemon.pinned_start_window.is_some());

            let task = daemon
                .transcription_task
                .take()
                .expect("recovery started transcription task");
            daemon
                .handle_transcription_result(&mut state, task.await)
                .await;
            assert!(state.is_idle());
            assert!(!default_out.exists(), "must honor original --file override");
            assert_eq!(
                fs::read_to_string(&override_out).unwrap(),
                "NOTES:hello recovered\n"
            );

            let result_body =
                fs::read_to_string(Config::runtime_dir().join(RECOVER_RESULT_FILE)).unwrap();
            let result_json: serde_json::Value = serde_json::from_str(&result_body).unwrap();
            assert_eq!(result_json["status"], "ok");

            // Second recover has nothing left and writes an empty result immediately.
            fs::write(Config::runtime_dir().join(RECOVER_TRIGGER_FILE), "2").unwrap();
            daemon.recover_cancelled_take(&mut state).await;
            assert!(state.is_idle());
            assert!(!Config::runtime_dir().join(RECOVER_TRIGGER_FILE).exists());
            let empty_body =
                fs::read_to_string(Config::runtime_dir().join(RECOVER_RESULT_FILE)).unwrap();
            let empty_json: serde_json::Value = serde_json::from_str(&empty_body).unwrap();
            assert_eq!(empty_json["status"], "empty");
        }

        #[tokio::test]
        async fn cancel_during_transcribing_preserves_pre_roll_count_and_recovers() {
            if !in_scratch_runtime(
                "cancel_during_transcribing_preserves_pre_roll_count_and_recovers",
            ) {
                return;
            }
            let dir = TempDir::new().unwrap();
            let out = dir.path().join("out.txt");
            let mut daemon = base_daemon(&out, "from transcribing");

            // 4000 pre-roll + 2.5s live speech.
            let mut samples = vec![-0.2_f32; 4_000];
            samples.extend(speech_tone(2.5));
            daemon.transcribing_pre_roll_samples = 4_000;
            let mut state = State::Transcribing { audio: samples };
            let mut capture = None;
            let mut streaming_handle = None;
            let mut streaming_session = None;
            let mut streaming_chain = None;
            let mut eager_transcriber = None;

            daemon
                .cancel_requested_session(
                    &mut state,
                    &mut capture,
                    &mut streaming_handle,
                    &mut streaming_session,
                    &mut streaming_chain,
                    &mut eager_transcriber,
                )
                .await;

            assert!(state.is_idle());
            assert!(daemon.cancelled_take.is_occupied());

            daemon.recover_cancelled_take(&mut state).await;
            assert_eq!(daemon.transcribing_pre_roll_samples, 4_000);
            // Failed-audio helper still excludes the pre-roll prefix.
            let stripped = daemon.failed_recording_audio(&state).unwrap();
            assert_eq!(stripped.len(), 40_000);

            let task = daemon.transcription_task.take().unwrap();
            daemon
                .handle_transcription_result(&mut state, task.await)
                .await;
            assert_eq!(fs::read_to_string(&out).unwrap(), "from transcribing\n");
        }

        #[tokio::test]
        async fn privacy_guard_skips_paused_history_and_excluded_apps() {
            if !in_scratch_runtime("privacy_guard_skips_paused_history_and_excluded_apps") {
                return;
            }
            let dir = TempDir::new().unwrap();
            let out = dir.path().join("out.txt");

            // 1. Paused history prevents buffering.
            let mut daemon = base_daemon(&out, "secret");
            daemon.config.history.paused = true;
            daemon.history = Arc::new(std::sync::Mutex::new(
                crate::history::recorder::Recorder::with_paths(
                    daemon.config.history.clone(),
                    dir.path().join("h"),
                    dir.path().join("h.db"),
                ),
            ));
            let mut state = State::Recording {
                started_at: Instant::now(),
                model_override: None,
            };
            let mut capture: Option<Box<dyn AudioCapture>> =
                Some(Box::new(FakeCapture(Some(speech_tone(3.0)))));
            daemon
                .cancel_requested_session(
                    &mut state,
                    &mut capture,
                    &mut None,
                    &mut None,
                    &mut None,
                    &mut None,
                )
                .await;
            assert!(!daemon.cancelled_take.is_occupied());

            // 2. Excluded password-manager app prevents buffering.
            let mut daemon = base_daemon(&out, "secret");
            daemon.test_focused_app = Some("org.keepassxc.KeePassXC".to_string());
            let mut state = State::Recording {
                started_at: Instant::now(),
                model_override: None,
            };
            let mut capture: Option<Box<dyn AudioCapture>> =
                Some(Box::new(FakeCapture(Some(speech_tone(3.0)))));
            daemon
                .cancel_requested_session(
                    &mut state,
                    &mut capture,
                    &mut None,
                    &mut None,
                    &mut None,
                    &mut None,
                )
                .await;
            assert!(!daemon.cancelled_take.is_occupied());
        }

        #[tokio::test]
        async fn too_short_tap_and_busy_recover_do_not_buffer_or_hang() {
            if !in_scratch_runtime("too_short_tap_and_busy_recover_do_not_buffer_or_hang") {
                return;
            }
            let dir = TempDir::new().unwrap();
            let out = dir.path().join("out.txt");
            let mut daemon = base_daemon(&out, "hello");

            // TooShort hotkey event passes allow_recovery = false -> never buffered.
            let mut state = State::Recording {
                started_at: Instant::now(),
                model_override: None,
            };
            let mut capture: Option<Box<dyn AudioCapture>> =
                Some(Box::new(FakeCapture(Some(speech_tone(3.0)))));
            daemon
                .cancel_requested_session_with_recovery(
                    &mut state,
                    &mut capture,
                    &mut None,
                    &mut None,
                    &mut None,
                    &mut None,
                    false,
                )
                .await;
            assert!(!daemon.cancelled_take.is_occupied());

            // Recover while busy writes an error result and removes the trigger.
            fs::create_dir_all(Config::runtime_dir()).unwrap();
            let mut busy = State::Recording {
                started_at: Instant::now(),
                model_override: None,
            };
            fs::write(Config::runtime_dir().join(RECOVER_TRIGGER_FILE), "1").unwrap();
            daemon.recover_cancelled_take(&mut busy).await;
            assert!(!Config::runtime_dir().join(RECOVER_TRIGGER_FILE).exists());
            let body = fs::read_to_string(Config::runtime_dir().join(RECOVER_RESULT_FILE)).unwrap();
            let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert_eq!(parsed["status"], "error");
        }

        #[tokio::test]
        async fn cancel_streaming_with_retained_pcm_recovers_to_original_file() {
            if !in_scratch_runtime("cancel_streaming_with_retained_pcm_recovers_to_original_file") {
                return;
            }
            let dir = TempDir::new().unwrap();
            fs::create_dir_all(Config::runtime_dir()).unwrap();
            let default_out = dir.path().join("default.txt");
            let stream_out = dir.path().join("stream-target.txt");
            let mut daemon = base_daemon(&default_out, "streamed then cancelled");

            let mut state = State::Streaming {
                started_at: Instant::now(),
                model_override: None,
                partial_buffer: String::new(),
                finalized_text: String::new(),
                typed_chars: 0,
                file_output_path: Some(stream_out.clone()),
            };
            let mut capture: Option<Box<dyn AudioCapture>> =
                Some(Box::new(FakeCapture(Some(speech_tone(2.5)))));
            daemon
                .cancel_requested_session(
                    &mut state,
                    &mut capture,
                    &mut None,
                    &mut Some(StreamingSession::new(0)),
                    &mut None,
                    &mut None,
                )
                .await;
            assert!(state.is_idle());
            assert!(daemon.cancelled_take.is_occupied());

            daemon.recover_cancelled_take(&mut state).await;
            let task = daemon.transcription_task.take().unwrap();
            daemon
                .handle_transcription_result(&mut state, task.await)
                .await;
            assert_eq!(
                fs::read_to_string(&stream_out).unwrap(),
                "streamed then cancelled\n"
            );
            assert!(!default_out.exists());
        }
    }
}
