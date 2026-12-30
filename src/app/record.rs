//! `voxtype record start|stop|toggle|cancel` — write override files for the
//! daemon and send the appropriate signal. The override files (model,
//! language, output_mode, profile, smart_auto_submit, auto_submit,
//! shift_enter_newlines)
//! are intentionally separate sentinels under `runtime_dir/`; merging them
//! would invent write-race surface that doesn't exist today (see
//! `docs/REFACTORING.md`).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use voxtype::daemon::{
    result_sidecar_path, trigger_stamp, RECOVER_RESULT_FILE, RECOVER_TRIGGER_FILE,
    SKIP_POST_PROCESS_FILE, START_REQUEST_FILE,
};
use voxtype::{config, daemon_status, RecordAction};

/// Send a record command to the running daemon via Unix signals or file triggers
pub(crate) fn send_record_command(
    config: &config::Config,
    action: RecordAction,
    top_level_model: Option<&str>,
    top_level_language: Option<&str>,
) -> anyhow::Result<()> {
    use voxtype::OutputModeOverride;

    if let RecordAction::Start {
        stdout,
        ref exec,
        foreground,
        no_vad,
        ..
    }
    | RecordAction::Toggle {
        stdout,
        ref exec,
        foreground,
        no_vad,
        ..
    } = action
    {
        if stdout || !exec.is_empty() || foreground || no_vad {
            anyhow::bail!(
                "--stdout, --exec, --foreground, and --no-vad require --oneshot (zero-daemon mode).\n  \
                 Example: voxtype --oneshot record start --stdout"
            );
        }
    }

    // Verify the daemon is alive before writing any override files; the
    // process-existence check (and stale-lockfile cleanup) lives in
    // `daemon_status::check_daemon_running`, so this stays in sync with the
    // checks in `voxtype meeting` and `voxtype status`.
    let pid = daemon_status::check_daemon_running()?;

    // Handle recover separately (uses file trigger instead of signal, #1193)
    if let RecordAction::Recover {
        wait,
        json,
        timeout,
        quiet,
    } = action
    {
        let runtime_dir = config::Config::runtime_dir();
        let trigger_file = runtime_dir.join(RECOVER_TRIGGER_FILE);
        let result_file = runtime_dir.join(RECOVER_RESULT_FILE);
        let _ = std::fs::remove_file(&result_file);
        std::fs::write(&trigger_file, trigger_stamp())
            .map_err(|e| anyhow::anyhow!("Failed to write recover trigger: {}", e))?;

        if wait {
            let outcome = await_recover_result(
                &trigger_file,
                &result_file,
                config.resolve_state_file().as_deref(),
                Duration::from_secs(timeout),
            );
            report_recover_outcome(&outcome, json, quiet);
            std::process::exit(outcome.exit_code());
        }

        match await_recover_ack(&trigger_file, &result_file, CANCEL_ACK_TIMEOUT) {
            Some(outcome) if outcome.status != "ok" => {
                report_recover_outcome(&outcome, false, quiet);
                std::process::exit(outcome.exit_code());
            }
            Some(_) => {}
            None => {
                if !quiet && trigger_file.exists() {
                    eprintln!(
                        "Warning: the daemon has not acknowledged the recover request after {}s",
                        CANCEL_ACK_TIMEOUT.as_secs()
                    );
                }
            }
        }
        return Ok(());
    }

    // Handle cancel separately (uses file trigger instead of signal)
    if matches!(action, RecordAction::Cancel) {
        let state_file = config.resolve_state_file();
        let runtime_dir = config::Config::runtime_dir();
        // A start whose signal the daemon has not handled yet still counts:
        // `record start; record cancel` back to back reaches this point
        // before the state file says "recording".
        let start_pending = runtime_dir.join(START_REQUEST_FILE).exists();
        let was_active = start_pending
            || state_file
                .as_deref()
                .is_some_and(|path| state_is_cancellable(&read_state(path)));

        let cancel_file = runtime_dir.join("cancel");
        std::fs::write(&cancel_file, trigger_stamp())
            .map_err(|e| anyhow::anyhow!("Failed to write cancel file: {}", e))?;

        // The daemon picks the trigger up on its next poll tick. Return only
        // once it has, so a command that follows (a `record toggle` in
        // particular, which decides start-vs-stop from the state file) sees
        // the cancelled state instead of the session it just cancelled. A
        // cancel sent while idle has nothing to wait for; its trigger is
        // consumed when the next recording starts.
        if let (true, Some(path)) = (was_active, state_file.as_deref()) {
            if !await_cancel(&cancel_file, path, CANCEL_ACK_TIMEOUT) {
                eprintln!(
                    "Warning: the daemon has not acknowledged the cancel after {}s",
                    CANCEL_ACK_TIMEOUT.as_secs()
                );
            }
        }
        return Ok(());
    }

    // Subcommand --model takes priority over top-level --model. Check it
    // before writing any override file, so a typo or an undownloaded model
    // fails here rather than after the user has spoken.
    let model_override = action.model_override().or(top_level_model);
    if let Some(model) = model_override {
        if let Err(problem) = voxtype::model_catalog::override_route(config, model) {
            anyhow::bail!("{problem}");
        }
    }

    // The language for this one recording (#484). Checked against the
    // engine and model the recording will use before anything is written.
    // `record start --language` fails on a language that cannot apply. The
    // top-level `voxtype --language X record start` was accepted and ignored
    // before, so there it only warns, and existing keybindings keep working.
    let language_override = match (action.language_override(), top_level_language) {
        (Some(language), _) => {
            voxtype::model_catalog::language_override_config(config, model_override, language)
                .map_err(|why| anyhow::anyhow!("--language: {why}"))?;
            Some(language)
        }
        (None, Some(language)) => {
            match voxtype::model_catalog::language_override_config(config, model_override, language)
            {
                Ok(_) => Some(language),
                Err(why) => {
                    eprintln!("Warning: --language is ignored for this recording: {why}");
                    None
                }
            }
        }
        (None, None) => None,
    };

    // Write output mode override file if specified
    // For file mode, format is "file" or "file:/path/to/file"
    if let Some(mode_override) = action.output_mode_override() {
        let override_file = config::Config::runtime_dir().join("output_mode_override");
        let mode_str = match mode_override {
            OutputModeOverride::Type => "type".to_string(),
            OutputModeOverride::Clipboard => "clipboard".to_string(),
            OutputModeOverride::Paste => "paste".to_string(),
            OutputModeOverride::File => {
                // Check if explicit path was provided with --file=path
                match action.file_path() {
                    Some(path) if !path.is_empty() => format!("file:{}", path),
                    _ => "file".to_string(),
                }
            }
        };
        std::fs::write(&override_file, mode_str)
            .map_err(|e| anyhow::anyhow!("Failed to write output mode override: {}", e))?;
    }

    // Write model override file if specified
    if let Some(model) = model_override {
        let override_file = config::Config::runtime_dir().join("model_override");
        std::fs::write(&override_file, model)
            .map_err(|e| anyhow::anyhow!("Failed to write model override: {}", e))?;
    }

    // Write language override file if specified
    if let Some(language) = language_override {
        let override_file = config::Config::runtime_dir().join("language_override");
        std::fs::write(&override_file, language)
            .map_err(|e| anyhow::anyhow!("Failed to write language override: {}", e))?;
    }

    // Write smart auto-submit override file if specified
    if let Some(enabled) = action.smart_auto_submit_override() {
        let override_file = config::Config::runtime_dir().join("smart_auto_submit_override");
        std::fs::write(&override_file, if enabled { "true" } else { "false" })
            .map_err(|e| anyhow::anyhow!("Failed to write smart auto-submit override: {}", e))?;
    }

    // Write profile override file if specified
    if let Some(profile_name) = action.profile() {
        // Validate that the profile exists in config
        if config.get_profile(profile_name).is_none() {
            let available = config.profile_names();
            if available.is_empty() {
                eprintln!("Error: Profile '{}' not found.", profile_name);
                eprintln!();
                eprintln!("No profiles are configured. Add profiles to your config.toml:");
                eprintln!();
                eprintln!("  [profiles.{}]", profile_name);
                eprintln!("  post_process_command = \"your-command-here\"");
            } else {
                eprintln!("Error: Profile '{}' not found.", profile_name);
                eprintln!();
                eprintln!(
                    "Available profiles: {}",
                    available
                        .iter()
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            std::process::exit(1);
        }

        let profile_file = config::Config::runtime_dir().join("profile_override");
        std::fs::write(&profile_file, profile_name)
            .map_err(|e| anyhow::anyhow!("Failed to write profile override: {}", e))?;
    }

    // Write auto_submit override file if specified
    if let Some(value) = action.auto_submit_override() {
        let override_file = config::Config::runtime_dir().join("auto_submit_override");
        std::fs::write(&override_file, if value { "true" } else { "false" })
            .map_err(|e| anyhow::anyhow!("Failed to write auto_submit override: {}", e))?;
    }

    // Write shift_enter_newlines override file if specified
    if let Some(value) = action.shift_enter_newlines_override() {
        let override_file = config::Config::runtime_dir().join("shift_enter_override");
        std::fs::write(&override_file, if value { "true" } else { "false" })
            .map_err(|e| anyhow::anyhow!("Failed to write shift_enter override: {}", e))?;
    }

    // Write the OSD suppression sentinel if --no-osd was passed. Only written,
    // never cleared here: like the other overrides the daemon consumes and
    // removes it, so a stale file cannot silence a later recording.
    if action.suppress_osd() {
        let override_file = config::Config::runtime_dir().join("no_osd_override");
        std::fs::write(&override_file, "true")
            .map_err(|e| anyhow::anyhow!("Failed to write no_osd override: {}", e))?;
    }

    // For toggle, we need to read current state to decide which signal to send
    let signal: libc::c_int = match &action {
        RecordAction::Start { .. } => libc::SIGUSR1,
        RecordAction::Stop { .. } => libc::SIGUSR2,
        RecordAction::Toggle { .. } => {
            // Read current state to determine action
            let state_file = match config.resolve_state_file() {
                Some(path) => path,
                None => {
                    eprintln!("Error: Cannot toggle recording without state_file configured.");
                    eprintln!();
                    eprintln!("Add to your config.toml:");
                    eprintln!("  state_file = \"auto\"");
                    eprintln!();
                    eprintln!("Or use explicit start/stop commands:");
                    eprintln!("  voxtype record start");
                    eprintln!("  voxtype record stop");
                    std::process::exit(1);
                }
            };

            let current_state =
                std::fs::read_to_string(&state_file).unwrap_or_else(|_| "idle".to_string());

            // "recording" covers the batch and eager paths. "streaming"
            // covers the Parakeet streaming path. Both are active
            // capture states whose toggle should send a stop signal,
            // not start a second session. Without this, toggling
            // during streaming silently starts a new session while
            // the original keeps running until the 60s safety
            // timeout fires — leaking audio into whatever window
            // has focus.
            let active = matches!(current_state.trim(), "recording" | "streaming");
            if active {
                libc::SIGUSR2 // Stop
            } else {
                libc::SIGUSR1 // Start
            }
        }
        RecordAction::Cancel | RecordAction::Recover { .. } => unreachable!(), // Handled above
    };

    // With --wait, clear a previous run's completion sidecar before signalling,
    // so the wait below cannot mistake it for this recording's outcome.
    let wait_target = match &action {
        RecordAction::Stop {
            wait: true,
            wait_file,
            ..
        } => {
            let path = resolve_wait_target(config, wait_file.as_deref()).ok_or_else(|| {
                anyhow::anyhow!(
                    "--wait needs a transcript file: start the recording with --file, \
                     set output.mode = \"file\", or pass --wait-file <PATH>"
                )
            })?;
            let _ = std::fs::remove_file(result_sidecar_path(&path));
            Some(path)
        }
        _ => None,
    };

    // Mark when this start was issued, so a `record cancel` that lands before
    // the daemon handles the signal still cancels it instead of being swept
    // up as a leftover.
    let start_request = runtime_dir_file(START_REQUEST_FILE);
    let no_feedback_override = runtime_dir_file("no_feedback_override");
    let post_process_override_file = runtime_dir_file("post_process_override");
    let skip_post_process_file = runtime_dir_file(SKIP_POST_PROCESS_FILE);
    let post_process_override = action.post_process_override();
    let wrote_skip_post_process = signal == libc::SIGUSR2 && post_process_override == Some(false);
    if signal == libc::SIGUSR1 {
        // Write the audio feedback suppression sentinel only when starting a
        // recording so `record toggle --no-feedback` on stop never leaves a
        // stale file behind for the next recording (#1141).
        if action.suppress_feedback() {
            std::fs::write(&no_feedback_override, "true")
                .map_err(|e| anyhow::anyhow!("Failed to write no_feedback override: {}", e))?;
        }
        if let Some(enabled) = post_process_override {
            std::fs::write(
                &post_process_override_file,
                if enabled { "true" } else { "false" },
            )
            .map_err(|e| anyhow::anyhow!("Failed to write post_process override: {}", e))?;
        }
        std::fs::write(&start_request, trigger_stamp())
            .map_err(|e| anyhow::anyhow!("Failed to write start request: {}", e))?;
    } else if wrote_skip_post_process {
        // `record stop --no-post-process` (or `record toggle --no-post-process`
        // while stopping) signals the daemon to skip post-processing for this
        // recording or abandon a running post-process command (#924).
        std::fs::write(&skip_post_process_file, trigger_stamp())
            .map_err(|e| anyhow::anyhow!("Failed to write skip_post_process trigger: {}", e))?;
    }

    let result = unsafe { libc::kill(pid, signal) };
    if result != 0 {
        if signal == libc::SIGUSR1 {
            let _ = std::fs::remove_file(&start_request);
            if action.suppress_feedback() {
                let _ = std::fs::remove_file(&no_feedback_override);
            }
            if post_process_override.is_some() {
                let _ = std::fs::remove_file(&post_process_override_file);
            }
        } else if wrote_skip_post_process {
            let _ = std::fs::remove_file(&skip_post_process_file);
        }
        return Err(anyhow::anyhow!(
            "Failed to send signal to daemon: {}",
            std::io::Error::last_os_error()
        ));
    }

    if let Some(transcript) = wait_target {
        let (as_json, timeout) = match &action {
            RecordAction::Stop { json, timeout, .. } => (*json, *timeout),
            _ => (false, 120),
        };
        let outcome = await_transcription(
            &transcript,
            config.resolve_state_file().as_deref(),
            Duration::from_secs(timeout),
        );
        report_outcome(&outcome, as_json);
        std::process::exit(outcome.exit_code());
    }

    Ok(())
}

/// Which transcript `--wait` should block on.
///
/// An explicit `--wait-file` wins. Otherwise the pending `--file` override this
/// recording was started with is used, so the common case needs no repetition;
/// failing that, a configured file-output path.
fn resolve_wait_target(config: &config::Config, explicit: Option<&str>) -> Option<PathBuf> {
    if let Some(path) = explicit {
        if !path.is_empty() {
            return Some(PathBuf::from(path));
        }
    }

    let pending =
        std::fs::read_to_string(config::Config::runtime_dir().join("output_mode_override")).ok();
    if let Some(value) = pending.as_deref().map(str::trim) {
        if let Some(path) = value.strip_prefix("file:") {
            let path = path.trim();
            if !path.is_empty() {
                return Some(PathBuf::from(path));
            }
        }
    }

    config.output.file_path.clone()
}

/// Outcome of a `--wait` stop, as reported to the caller.
struct WaitOutcome {
    status: String,
    text: String,
    message: Option<String>,
}

impl WaitOutcome {
    fn exit_code(&self) -> i32 {
        match self.status.as_str() {
            "ok" => 0,
            "empty" => 3,
            "timeout" => 4,
            _ => 1,
        }
    }
}

/// Block until the daemon publishes this recording's outcome.
///
/// The daemon writes the completion sidecar after the transcript itself, so
/// seeing the sidecar means the transcript is complete. A state file that
/// returns to idle without one is the backstop: that means the recording ended
/// down a path that produced no transcript.
///
/// `state_file` is the daemon's resolved state file. With `state_file` disabled
/// there is no idle backstop, so only the sidecar or the timeout ends the wait.
fn await_transcription(
    transcript: &Path,
    state_file: Option<&Path>,
    timeout: Duration,
) -> WaitOutcome {
    const POLL: Duration = Duration::from_millis(50);
    // How long to keep looking for a sidecar after the daemon reports idle.
    const SETTLE: Duration = Duration::from_millis(750);

    let sidecar = result_sidecar_path(transcript);
    let deadline = Instant::now() + timeout;
    let mut idle_since: Option<Instant> = None;

    loop {
        if let Ok(body) = std::fs::read_to_string(&sidecar) {
            let _ = std::fs::remove_file(&sidecar);
            return finish(transcript, &body);
        }

        let state = state_file
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        if state == "idle" {
            match idle_since {
                Some(since) if since.elapsed() >= SETTLE => {
                    return WaitOutcome {
                        status: "empty".to_string(),
                        text: String::new(),
                        message: Some(
                            "the daemon returned to idle without producing a transcript"
                                .to_string(),
                        ),
                    };
                }
                Some(_) => {}
                None => idle_since = Some(Instant::now()),
            }
        } else {
            idle_since = None;
        }

        if Instant::now() >= deadline {
            return WaitOutcome {
                status: "timeout".to_string(),
                text: String::new(),
                message: Some(format!(
                    "no outcome within {}s (daemon state: {})",
                    timeout.as_secs(),
                    if state_file.is_none() {
                        "unknown, state_file is disabled"
                    } else if state.is_empty() {
                        "unknown"
                    } else {
                        &state
                    }
                )),
            };
        }

        std::thread::sleep(POLL);
    }
}

/// Turn a sidecar body into an outcome, reading the transcript when there is one.
fn finish(transcript: &Path, sidecar_body: &str) -> WaitOutcome {
    let parsed: serde_json::Value = match serde_json::from_str(sidecar_body.trim()) {
        Ok(value) => value,
        Err(e) => {
            return WaitOutcome {
                status: "error".to_string(),
                text: String::new(),
                message: Some(format!("unreadable completion record: {}", e)),
            }
        }
    };

    let status = parsed
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("error")
        .to_string();
    let message = parsed
        .get("message")
        .and_then(|v| v.as_str())
        .map(str::to_string);

    let text = if status == "ok" {
        std::fs::read_to_string(transcript)
            .map(|t| t.trim_end_matches('\n').to_string())
            .unwrap_or_default()
    } else {
        String::new()
    };

    WaitOutcome {
        status,
        text,
        message,
    }
}

/// Print the outcome: one JSON object, or the transcript on stdout.
fn report_outcome(outcome: &WaitOutcome, as_json: bool) {
    if as_json {
        let body = serde_json::json!({
            "status": outcome.status,
            "text": outcome.text,
            "chars": outcome.text.chars().count(),
            "message": outcome.message,
        });
        println!("{}", body);
        return;
    }

    if outcome.status == "ok" {
        println!("{}", outcome.text);
    } else if let Some(message) = &outcome.message {
        eprintln!("{}: {}", outcome.status, message);
    } else {
        eprintln!("{}", outcome.status);
    }
}

/// How long `record cancel` waits for the daemon to act on the trigger. The
/// daemon polls every 100ms, so this only runs out if it is wedged.
const CANCEL_ACK_TIMEOUT: Duration = Duration::from_secs(2);

fn read_state(state_file: &Path) -> String {
    std::fs::read_to_string(state_file)
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// States a `record cancel` acts on; mirrors the daemon's cancel handling.
fn state_is_cancellable(state: &str) -> bool {
    matches!(state, "recording" | "streaming" | "transcribing")
}

fn runtime_dir_file(name: &str) -> PathBuf {
    config::Config::runtime_dir().join(name)
}

/// Wait for the daemon to consume the `recover` trigger without blocking on
/// transcription. If the daemon rejected the request immediately (nothing to
/// recover, expired, or busy), it writes `recover_result` before removing the
/// trigger file, so we return that outcome directly.
fn await_recover_ack(
    trigger_file: &Path,
    result_file: &Path,
    timeout: Duration,
) -> Option<RecoverOutcome> {
    const POLL: Duration = Duration::from_millis(20);
    let deadline = Instant::now() + timeout;
    loop {
        if !trigger_file.exists() {
            return std::fs::read_to_string(result_file).ok().map(|body| {
                let _ = std::fs::remove_file(result_file);
                parse_recover_result(&body)
            });
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(POLL);
    }
}

/// Outcome of a `voxtype record recover` request.
struct RecoverOutcome {
    status: String,
    chars: usize,
    message: Option<String>,
}

impl RecoverOutcome {
    fn exit_code(&self) -> i32 {
        match self.status.as_str() {
            "ok" => 0,
            "empty" => 3,
            "timeout" => 4,
            _ => 1,
        }
    }
}

/// Wait until the daemon publishes `recover_result`, or until timeout / idle
/// backstop after the trigger has been consumed so `--wait` never hangs.
fn await_recover_result(
    trigger_file: &Path,
    result_file: &Path,
    state_file: Option<&Path>,
    timeout: Duration,
) -> RecoverOutcome {
    const POLL: Duration = Duration::from_millis(50);
    const SETTLE: Duration = Duration::from_millis(750);

    let deadline = Instant::now() + timeout;
    let mut idle_since: Option<Instant> = None;

    loop {
        if let Ok(body) = std::fs::read_to_string(result_file) {
            let _ = std::fs::remove_file(result_file);
            return parse_recover_result(&body);
        }

        if !trigger_file.exists() {
            let state = state_file
                .and_then(|path| std::fs::read_to_string(path).ok())
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            if state == "idle" {
                match idle_since {
                    Some(since) if since.elapsed() >= SETTLE => {
                        return RecoverOutcome {
                            status: "empty".to_string(),
                            chars: 0,
                            message: Some(
                                "the daemon returned to idle without producing a recovered transcript"
                                    .to_string(),
                            ),
                        };
                    }
                    Some(_) => {}
                    None => idle_since = Some(Instant::now()),
                }
            } else {
                idle_since = None;
            }
        }

        if Instant::now() >= deadline {
            return RecoverOutcome {
                status: "timeout".to_string(),
                chars: 0,
                message: Some(format!("no recovery outcome within {}s", timeout.as_secs())),
            };
        }

        std::thread::sleep(POLL);
    }
}

fn parse_recover_result(body: &str) -> RecoverOutcome {
    let parsed: serde_json::Value = match serde_json::from_str(body.trim()) {
        Ok(value) => value,
        Err(e) => {
            return RecoverOutcome {
                status: "error".to_string(),
                chars: 0,
                message: Some(format!("unreadable recovery record: {}", e)),
            }
        }
    };
    RecoverOutcome {
        status: parsed
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("error")
            .to_string(),
        chars: parsed.get("chars").and_then(|v| v.as_u64()).unwrap_or(0) as usize,
        message: parsed
            .get("message")
            .and_then(|v| v.as_str())
            .map(str::to_string),
    }
}

fn report_recover_outcome(outcome: &RecoverOutcome, as_json: bool, quiet: bool) {
    if as_json {
        let body = serde_json::json!({
            "status": outcome.status,
            "chars": outcome.chars,
            "message": outcome.message,
        });
        println!("{}", body);
        return;
    }

    if quiet {
        return;
    }

    if outcome.status == "ok" {
        if let Some(message) = &outcome.message {
            eprintln!("{}", message);
        }
    } else if let Some(message) = &outcome.message {
        eprintln!("{}: {}", outcome.status, message);
    } else {
        eprintln!("{}", outcome.status);
    }
}

/// Wait until the daemon has consumed the cancel trigger and left the
/// cancellable states. Returns `false` on timeout.
///
/// Both conditions matter: a cancel that raced its start signal is consumed
/// only once capture is live, so the state file can still read "idle" while
/// the cancel is pending.
fn await_cancel(cancel_file: &Path, state_file: &Path, timeout: Duration) -> bool {
    const POLL: Duration = Duration::from_millis(20);
    let deadline = Instant::now() + timeout;
    loop {
        if !cancel_file.exists() && !state_is_cancellable(&read_state(state_file)) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_waits_until_the_daemon_leaves_recording() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        std::fs::write(&state, "recording\n").unwrap();

        let writer_state = state.clone();
        let daemon = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            // Mirror the daemon's atomic write; a plain fs::write truncates
            // first and this reader can catch the empty window.
            let tmp = writer_state.with_extension("tmp");
            std::fs::write(&tmp, "idle\n").unwrap();
            std::fs::rename(&tmp, &writer_state).unwrap();
        });

        let cancel = dir.path().join("cancel");
        let started = Instant::now();
        assert!(await_cancel(&cancel, &state, Duration::from_secs(2)));
        // Returned only after the simulated daemon went idle, so a
        // `record toggle` issued next reads idle and sends a start.
        assert!(started.elapsed() >= Duration::from_millis(150));
        assert_eq!(read_state(&state), "idle");
        daemon.join().unwrap();
    }

    #[test]
    fn cancel_wait_gives_up_on_a_wedged_daemon() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        std::fs::write(&state, "transcribing\n").unwrap();

        let cancel = dir.path().join("cancel");
        assert!(!await_cancel(&cancel, &state, Duration::from_millis(100)));
    }

    #[test]
    fn cancel_racing_a_start_waits_for_the_trigger_to_be_consumed() {
        // `record start; record cancel` back to back: the state file still
        // reads idle, but the cancel is pending against the start the daemon
        // is about to act on. Returning here would let a following toggle
        // decide from a state that is about to change.
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        let cancel = dir.path().join("cancel");
        std::fs::write(&state, "idle\n").unwrap();
        std::fs::write(&cancel, trigger_stamp()).unwrap();

        let (writer_state, writer_cancel) = (state.clone(), cancel.clone());
        let daemon = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            std::fs::write(&writer_state, "recording\n").unwrap();
            std::thread::sleep(Duration::from_millis(100));
            std::fs::remove_file(&writer_cancel).unwrap();
            std::fs::write(&writer_state, "idle\n").unwrap();
        });

        let started = Instant::now();
        assert!(await_cancel(&cancel, &state, Duration::from_secs(2)));
        assert!(started.elapsed() >= Duration::from_millis(200));
        assert!(!cancel.exists());
        daemon.join().unwrap();
    }

    #[test]
    fn only_active_states_are_cancellable() {
        for s in ["recording", "streaming", "transcribing"] {
            assert!(state_is_cancellable(s), "{s}");
        }
        for s in ["idle", "", "outputting", "stopped"] {
            assert!(!state_is_cancellable(s), "{s}");
        }
    }

    fn config_with_state_file(value: &str) -> config::Config {
        config::Config {
            state_file: Some(value.to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn wait_reads_a_custom_state_file() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("custom-state");
        std::fs::write(&state, "idle\n").unwrap();
        let config = config_with_state_file(state.to_str().unwrap());

        let outcome = await_transcription(
            &dir.path().join("transcript.txt"),
            config.resolve_state_file().as_deref(),
            Duration::from_secs(10),
        );

        assert_eq!(outcome.status, "empty");
    }

    #[test]
    fn wait_ignores_the_default_state_file_when_a_custom_one_is_set() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("custom-state");
        std::fs::write(&state, "transcribing\n").unwrap();
        let config = config_with_state_file(state.to_str().unwrap());

        let outcome = await_transcription(
            &dir.path().join("transcript.txt"),
            config.resolve_state_file().as_deref(),
            Duration::from_millis(200),
        );

        assert_eq!(outcome.status, "timeout");
        assert!(outcome.message.unwrap().contains("transcribing"));
    }

    #[test]
    fn wait_with_state_file_disabled_falls_back_to_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let config = config_with_state_file("disabled");
        assert!(config.resolve_state_file().is_none());

        let outcome = await_transcription(
            &dir.path().join("transcript.txt"),
            config.resolve_state_file().as_deref(),
            Duration::from_millis(200),
        );

        assert_eq!(outcome.status, "timeout");
        assert!(outcome.message.unwrap().contains("state_file is disabled"));
    }

    #[test]
    fn wait_prefers_the_completion_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let transcript = dir.path().join("transcript.txt");
        std::fs::write(&transcript, "hello\n").unwrap();
        std::fs::write(result_sidecar_path(&transcript), r#"{"status":"ok"}"#).unwrap();

        let outcome = await_transcription(&transcript, None, Duration::from_secs(10));

        assert_eq!(outcome.status, "ok");
        assert_eq!(outcome.text, "hello");
    }

    #[test]
    fn recover_wait_reads_empty_outcome_without_hanging() {
        let dir = tempfile::tempdir().unwrap();
        let trigger = dir.path().join("recover");
        let result = dir.path().join("recover_result");
        std::fs::write(&trigger, "1").unwrap();
        std::fs::write(
            &result,
            r#"{"status":"empty","chars":0,"message":"nothing to recover"}"#,
        )
        .unwrap();
        std::fs::remove_file(&trigger).unwrap();

        let outcome = await_recover_result(&trigger, &result, None, Duration::from_secs(5));
        assert_eq!(outcome.status, "empty");
        assert_eq!(outcome.exit_code(), 3);
        assert_eq!(outcome.message.as_deref(), Some("nothing to recover"));
        assert!(!result.exists());
    }

    #[test]
    fn recover_ack_returns_immediate_empty_result_or_none_when_transcribing() {
        let dir = tempfile::tempdir().unwrap();
        let trigger = dir.path().join("recover");
        let result = dir.path().join("recover_result");

        // Trigger consumed with no result yet => transcription underway.
        assert!(await_recover_ack(&trigger, &result, Duration::from_millis(100)).is_none());

        // Trigger consumed after daemon wrote empty result => returns outcome.
        std::fs::write(
            &result,
            r#"{"status":"empty","chars":0,"message":"expired"}"#,
        )
        .unwrap();
        let outcome = await_recover_ack(&trigger, &result, Duration::from_millis(100))
            .expect("immediate rejection returned");
        assert_eq!(outcome.status, "empty");
        assert_eq!(outcome.exit_code(), 3);
    }

    #[test]
    fn recover_wait_idle_backstop_exits_if_daemon_returns_idle_without_result() {
        let dir = tempfile::tempdir().unwrap();
        let trigger = dir.path().join("recover");
        let result = dir.path().join("recover_result");
        let state = dir.path().join("state");
        std::fs::write(&state, "idle\n").unwrap();

        let outcome = await_recover_result(&trigger, &result, Some(&state), Duration::from_secs(5));
        assert_eq!(outcome.status, "empty");
        assert_eq!(outcome.exit_code(), 3);
    }
}
