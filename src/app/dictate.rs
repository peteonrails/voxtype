//! Zero-daemon one-shot CLI dictation (`voxtype dictate`).
//!
//! Keeps idle resident RAM at 0 MB:
//! - `start` / `toggle` acquires `dictate.lock` (`flock(2)`), clears any stale
//!   PID immediately, and either spawns a detached background worker (default,
//!   `--exec`, `--output-mode`) or runs in the foreground (`--stdout`,
//!   `--foreground`).
//! - Recording begins immediately while VoxASR, `TextProcessor`, `Vocabularies`,
//!   and VAD load on a background thread so stop-to-output latency is just warm
//!   inference.
//! - `stop` sends `SIGINT` and waits for `dictate.lock` to be released. The
//!   worker stops mic capture, acquires `dictate.turn`, releases `dictate.lock`
//!   (allowing a new recording to start immediately), runs VAD -> transcribe ->
//!   `TextProcessor` -> optional `[output.post_process]` -> delivery, releases
//!   `dictate.turn`, and exits cleanly to 0 MB RAM.
//! - `cancel` sends `SIGTERM`; the worker stops capture, releases `dictate.lock`
//!   without waiting for `dictate.turn`, and exits without delivering text.

use anyhow::{bail, Context};
use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::io::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;
use tokio::signal::unix::{signal, SignalKind};
use voxtype::audio::feedback::{AudioFeedback, SoundEvent};
use voxtype::config::{Config, FileMode, OutputConfig, OutputMode, PostProcessConfig};
use voxtype::dictate::{
    create_dictate_vad, probe_status, signal_and_wait_unlock, DictateLock, TurnLock,
};
use voxtype::output::post_process::PostProcessor;
use voxtype::output::{self, OutputOptions};
use voxtype::text::vocabulary::{Vocabularies, Vocabulary};
use voxtype::text::TextProcessor;
use voxtype::transcribe::{self, Transcriber};
use voxtype::vad::{self, VadInit};
use voxtype::{
    audio, model_catalog, DictateAction, DictateOutputMode, DictateStartArgs, OutputModeOverride,
    RecordAction,
};

const ENV_WORKER: &str = "VOXTYPE_DICTATE_WORKER";
const ENV_LOCK_FD: &str = "VOXTYPE_DICTATE_LOCK_FD";
const ENV_READY_FD: &str = "VOXTYPE_DICTATE_READY_FD";

const PID_WAIT_TIMEOUT: Duration = Duration::from_secs(2);
const UNLOCK_WAIT_TIMEOUT: Duration = Duration::from_secs(15);

/// Entry point for `voxtype --oneshot record <action>` (and `voxtype record --oneshot <action>`).
///
/// Maps `RecordAction` onto the zero-daemon one-shot implementation while
/// honoring every per-recording flag that `voxtype record` supports.
pub(crate) async fn run_oneshot_record(
    mut config: Config,
    action: RecordAction,
    top_level_model: Option<&str>,
    top_level_language: Option<&str>,
) -> anyhow::Result<()> {
    if let Some(auto_submit) = action.auto_submit_override() {
        config.output.auto_submit = auto_submit;
    }
    if let Some(shift_enter) = action.shift_enter_newlines_override() {
        config.output.shift_enter_newlines = shift_enter;
    }
    if let Some(smart) = action.smart_auto_submit_override() {
        config.text.smart_auto_submit = smart;
    }

    let post_process_override = action.post_process_override();
    if let Some(enabled) = post_process_override {
        config.output.post_process_enabled = enabled;
    }

    let output_mode = action.output_mode_override().map(|m| match m {
        OutputModeOverride::Type => DictateOutputMode::Type,
        OutputModeOverride::Clipboard => DictateOutputMode::Clipboard,
        OutputModeOverride::Paste => DictateOutputMode::Paste,
        OutputModeOverride::File => DictateOutputMode::File,
    });
    let file = action
        .file_path()
        .filter(|p| !p.is_empty())
        .map(std::path::PathBuf::from);

    let dictate_action = match action {
        RecordAction::Start {
            model,
            language,
            profile,
            no_feedback,
            stdout,
            exec,
            foreground,
            no_vad,
            ..
        } => DictateAction::Start(DictateStartArgs {
            stdout,
            exec,
            output_mode,
            file,
            model,
            language,
            profile,
            foreground,
            no_vad,
            no_feedback,
        }),
        RecordAction::Toggle {
            model,
            language,
            profile,
            no_feedback,
            stdout,
            exec,
            foreground,
            no_vad,
            ..
        } => DictateAction::Toggle(DictateStartArgs {
            stdout,
            exec,
            output_mode,
            file,
            model,
            language,
            profile,
            foreground,
            no_vad,
            no_feedback,
        }),
        RecordAction::Stop { .. } => DictateAction::Stop,
        RecordAction::Cancel => DictateAction::Cancel,
        RecordAction::Recover { .. } => {
            anyhow::bail!(
                "`voxtype record recover` requires the running daemon (cancelled audio is held \
                 in daemon memory only and is not available with --oneshot)."
            );
        }
    };

    run_dictate(config, dictate_action, top_level_model, top_level_language).await
}

/// Entry point for `voxtype dictate <action>`.
pub(crate) async fn run_dictate(
    mut config: Config,
    action: DictateAction,
    top_level_model: Option<&str>,
    top_level_language: Option<&str>,
) -> anyhow::Result<()> {
    let runtime_dir = Config::runtime_dir();

    match action {
        DictateAction::Status { json } => {
            let state =
                probe_status(&runtime_dir).context("Failed to probe dictate.lock status")?;
            if json {
                println!("{{\"state\":\"{}\"}}", state.as_str());
            } else {
                println!("{}", state.as_str());
            }
            Ok(())
        }
        DictateAction::Stop => {
            let _ = signal_and_wait_unlock(
                &runtime_dir,
                libc::SIGINT,
                PID_WAIT_TIMEOUT,
                UNLOCK_WAIT_TIMEOUT,
            )
            .context("Failed to stop active dictation")?;
            Ok(())
        }
        DictateAction::Cancel => {
            let _ = signal_and_wait_unlock(
                &runtime_dir,
                libc::SIGTERM,
                PID_WAIT_TIMEOUT,
                UNLOCK_WAIT_TIMEOUT,
            )
            .context("Failed to cancel active dictation")?;
            Ok(())
        }
        DictateAction::Start(args) => {
            start_or_toggle(
                &mut config,
                &runtime_dir,
                args,
                top_level_model,
                top_level_language,
                false,
            )
            .await
        }
        DictateAction::Toggle(args) => {
            start_or_toggle(
                &mut config,
                &runtime_dir,
                args,
                top_level_model,
                top_level_language,
                true,
            )
            .await
        }
    }
}

async fn start_or_toggle(
    config: &mut Config,
    runtime_dir: &Path,
    args: DictateStartArgs,
    top_level_model: Option<&str>,
    top_level_language: Option<&str>,
    is_toggle: bool,
) -> anyhow::Result<()> {
    // Worker re-exec path: inherit the live flock and readiness pipe from the
    // parent starter process and run the capture + concurrent-load pipeline.
    if std::env::var_os(ENV_WORKER).is_some() {
        return run_inherited_worker(
            config,
            runtime_dir,
            args,
            top_level_model,
            top_level_language,
        )
        .await;
    }

    // Try to acquire dictate.lock without blocking.
    let Some(lock) =
        DictateLock::try_acquire(runtime_dir).context("Failed to acquire dictate.lock")?
    else {
        if is_toggle {
            // Already recording -> toggle means stop.
            let _ = signal_and_wait_unlock(
                runtime_dir,
                libc::SIGINT,
                PID_WAIT_TIMEOUT,
                UNLOCK_WAIT_TIMEOUT,
            )
            .context("Failed to stop active dictation")?;
        }
        // For `start` while already recording, exit 0 cleanly (idempotent).
        return Ok(());
    };

    // Validate profile/model/language/output overrides before detaching so
    // typos fail immediately with a clear error instead of dying silently.
    apply_start_overrides(config, &args, top_level_model, top_level_language)?;

    // `--stdout` must stay in the foreground so stdout remains connected to the
    // caller's terminal or pipe.
    if args.stdout || args.foreground {
        lock.write_pid(std::process::id())
            .context("Failed to publish worker PID to dictate.lock")?;
        return run_recording_session(config, runtime_dir, lock, None, &args).await;
    }

    spawn_background_worker(lock)
}

async fn run_inherited_worker(
    config: &mut Config,
    runtime_dir: &Path,
    args: DictateStartArgs,
    top_level_model: Option<&str>,
    top_level_language: Option<&str>,
) -> anyhow::Result<()> {
    let lock_fd = take_inherited_fd(ENV_LOCK_FD)?;
    let ready_fd = take_inherited_fd(ENV_READY_FD)?;
    // Clean up internal env vars before any child command (`--exec`, output
    // hooks, typing drivers) can spawn and inherit them.
    // SAFETY: worker is single-task at entry before spawning background threads.
    unsafe {
        std::env::remove_var(ENV_WORKER);
        std::env::remove_var(ENV_LOCK_FD);
        std::env::remove_var(ENV_READY_FD);
    }

    // SAFETY: `lock_fd` was inherited from the parent starter holding LOCK_EX.
    let lock = unsafe { DictateLock::from_inherited_fd(lock_fd) }
        .context("Worker failed to adopt inherited dictate.lock fd")?;
    // Re-enable CLOEXEC on ready_fd so child commands cannot keep the parent
    // blocked waiting for EOF on the readiness pipe.
    set_cloexec(ready_fd)?;
    // SAFETY: `ready_fd` was inherited exclusively for reporting startup status.
    let mut ready_pipe = unsafe { File::from_raw_fd(ready_fd) };

    if let Err(err) = apply_start_overrides(config, &args, top_level_model, top_level_language) {
        send_ready_err(&mut ready_pipe, &err);
        return Err(err);
    }

    run_recording_session(config, runtime_dir, lock, Some(ready_pipe), &args).await
}

fn take_inherited_fd(var: &str) -> anyhow::Result<RawFd> {
    let val =
        std::env::var(var).with_context(|| format!("Missing inherited worker env var {var}"))?;
    val.parse::<RawFd>()
        .with_context(|| format!("Invalid file descriptor in {var}: {val:?}"))
}

fn set_cloexec(fd: RawFd) -> std::io::Result<()> {
    // SAFETY: `fd` is a valid open file descriptor.
    if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

fn make_cloexec_pipe() -> std::io::Result<(File, File)> {
    let mut fds = [0 as RawFd; 2];
    // SAFETY: `fds` is a valid 2-element array for `pipe(2)`.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    if let Err(e) = set_cloexec(fds[0]).and_then(|()| set_cloexec(fds[1])) {
        unsafe {
            libc::close(fds[0]);
            libc::close(fds[1]);
        }
        return Err(e);
    }
    // SAFETY: both descriptors were just created by `pipe(2)`.
    let read_end = unsafe { File::from_raw_fd(fds[0]) };
    let write_end = unsafe { File::from_raw_fd(fds[1]) };
    Ok((read_end, write_end))
}

/// Spawn a detached background worker that inherits the active `flock` on
/// `dictate.lock` and reports readiness once signal handlers and mic capture
/// are live.
fn spawn_background_worker(lock: DictateLock) -> anyhow::Result<()> {
    let exe = std::env::current_exe().context("Failed to locate current voxtype executable")?;
    let forwarded_args: Vec<_> = std::env::args_os().skip(1).collect();
    let (mut ready_read, ready_write) =
        make_cloexec_pipe().context("Failed to create dictation readiness pipe")?;

    let lock_fd = lock.as_raw_fd();
    let ready_w_fd = ready_write.as_raw_fd();

    let mut cmd = Command::new(&exe);
    cmd.args(&forwarded_args)
        .env(ENV_WORKER, "1")
        .env(ENV_LOCK_FD, lock_fd.to_string())
        .env(ENV_READY_FD, ready_w_fd.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    // SAFETY: every call inside `pre_exec` (`setsid`, `fcntl`, `sigemptyset`,
    // `sigaddset`, `sigprocmask`) is strictly POSIX async-signal-safe.
    unsafe {
        cmd.pre_exec(move || {
            // Detach from caller's session/terminal so closing the terminal or
            // compositor spawn wrapper never SIGHUPs the background worker.
            let _ = libc::setsid();

            // Clear CLOEXEC on the two descriptors we explicitly hand off.
            if libc::fcntl(lock_fd, libc::F_SETFD, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::fcntl(ready_w_fd, libc::F_SETFD, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }

            // Block SIGINT/SIGTERM across exec so an immediate `dictate stop`
            // or `dictate cancel` stays queued until the worker registers its
            // Tokio signal handlers.
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGINT);
            libc::sigaddset(&mut set, libc::SIGTERM);
            libc::sigprocmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
            Ok(())
        });
    }

    let child = cmd
        .spawn()
        .context("Failed to spawn background dictation worker")?;

    // Publish the worker PID while the parent STILL holds LOCK_EX (after
    // `try_acquire` already truncated any stale PID to 0 bytes). Then close
    // the parent's copy of the lock fd WITHOUT clearing the PID — the child
    // already holds the exact same open file description lock.
    lock.write_pid(child.id())
        .context("Failed to write worker PID to dictate.lock")?;
    lock.hand_off_to_child();
    drop(ready_write);

    // Wait for the worker to confirm signal handlers + audio capture started.
    let mut status = String::new();
    ready_read
        .read_to_string(&mut status)
        .context("Failed reading readiness status from dictation worker")?;

    let status = status.trim();
    if status == "OK" {
        Ok(())
    } else if let Some(msg) = status.strip_prefix("ERR:") {
        bail!("{}", msg.trim());
    } else {
        bail!("Dictation worker exited before recording started");
    }
}

fn send_ready_ok(pipe: &mut Option<File>) {
    if let Some(mut f) = pipe.take() {
        let _ = f.write_all(b"OK\n");
        let _ = f.flush();
    }
}

fn send_ready_err(pipe: &mut File, err: &anyhow::Error) {
    let single_line = err.to_string().replace('\n', " ");
    let _ = writeln!(pipe, "ERR:{single_line}");
    let _ = pipe.flush();
}

/// Apply subcommand overrides (`--profile`, `--model`, `--language`,
/// `--output-mode`, `--file`, `--no-feedback`) on top of the already-layered
/// `Config`.
fn apply_start_overrides(
    config: &mut Config,
    args: &DictateStartArgs,
    top_level_model: Option<&str>,
    top_level_language: Option<&str>,
) -> anyhow::Result<()> {
    // 1. Named profile
    if let Some(profile_name) = args.profile.as_deref() {
        let profile = config.get_profile(profile_name).cloned().ok_or_else(|| {
            let available = config.profile_names();
            if available.is_empty() {
                anyhow::anyhow!(
                    "Profile '{profile_name}' not found (no profiles configured in config.toml)"
                )
            } else {
                let list = available
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                anyhow::anyhow!("Profile '{profile_name}' not found. Available: {list}")
            }
        })?;

        if let Some(engine_name) = profile.engine.as_deref() {
            if let Ok(source) = engine_name.parse::<voxtype::config::DictationSource>() {
                config.set_dictation_source(source);
            } else if let Ok(engine) = engine_name.parse::<voxtype::config::TranscriptionEngine>() {
                config.engine = engine;
            }
        }
        if let Some(model) = profile.model.as_deref() {
            apply_model_override(config, model)?;
        }
        if let Some(lang) = profile.language.as_deref() {
            config.apply_language_override(lang, "profile.language");
        }
        if let Some(mode) = profile.output_mode {
            config.output.mode = mode;
        }
    }

    // 2. Subcommand `--model` takes priority over top-level `--model`
    if let Some(model) = args.model.as_deref() {
        apply_model_override(config, model)?;
    } else if let Some(model) = top_level_model {
        // Already applied by `apply_cli_overrides`, keep explicit validation
        // consistent if needed.
        let _ = model;
    }

    // 3. Subcommand `--language` takes priority over top-level `--language`
    if let Some(language) = args.language.as_deref() {
        model_catalog::language_override_config(config, args.model.as_deref(), language)
            .map_err(|why| anyhow::anyhow!("--language: {why}"))?;
        config.apply_language_override(language, "--language");
    } else if let Some(language) = top_level_language {
        let _ = language;
    }

    // 4. Output mode / file path overrides
    if let Some(path) = args.file.as_ref() {
        config.output.mode = OutputMode::File;
        config.output.file_path = Some(path.clone());
    }
    if let Some(mode) = args.output_mode {
        config.output.mode = match mode {
            DictateOutputMode::Type => OutputMode::Type,
            DictateOutputMode::Clipboard => OutputMode::Clipboard,
            DictateOutputMode::Paste => OutputMode::Paste,
            DictateOutputMode::File => OutputMode::File,
        };
    }

    if args.no_feedback {
        config.audio.feedback.enabled = false;
    }

    Ok(())
}

fn apply_model_override(config: &mut Config, model: &str) -> anyhow::Result<()> {
    match model_catalog::override_route(config, model) {
        Ok(model_catalog::OverrideRoute::WhisperManager) => {
            config.whisper.model = model.to_string();
            Ok(())
        }
        Ok(model_catalog::OverrideRoute::Active) => Ok(()),
        Ok(model_catalog::OverrideRoute::Separate { engine, model }) => {
            *config = model_catalog::override_config(config, engine, &model);
            Ok(())
        }
        Err(problem) => bail!("{problem}"),
    }
}

/// Preloaded runtime bundle built concurrently while the user speaks.
struct LoadedPipeline {
    transcriber: Box<dyn Transcriber>,
    text_processor: TextProcessor,
    vocabularies: Vocabularies,
    vad: Option<VadInit>,
}

fn load_pipeline_blocking(
    config: &Config,
    profile_name: Option<&str>,
    no_vad: bool,
) -> anyhow::Result<LoadedPipeline> {
    let vocabularies = Vocabularies::load(config);
    let active_vocab = vocabularies.for_profile(profile_name);

    let transcriber =
        transcribe::create_transcriber(config).context("Failed to initialize transcriber")?;
    transcriber.prepare();
    if let Some(vocab) = active_vocab {
        let terms: Vec<String> = vocab.terms().map(str::to_string).collect();
        transcriber.set_vocabulary(&terms);
    }

    let text_processor =
        TextProcessor::new_for_config(&config.text, config.text_language(), config);

    let vad = match create_dictate_vad(config, no_vad) {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!("{}", vad::unavailable_notice(&config.vad, &e).1);
            None
        }
    };

    Ok(LoadedPipeline {
        transcriber,
        text_processor,
        vocabularies,
        vad,
    })
}

fn unblock_stop_signals() {
    // SAFETY: unblocking SIGINT/SIGTERM after Tokio's signal handlers are
    // registered ensures any signal queued during startup is delivered now.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut());
    }
}

/// Core zero-daemon recording session: start mic immediately, load VoxASR +
/// TextProcessor concurrently, wait for SIGINT (stop) or SIGTERM (cancel),
/// then transcribe and deliver in spoken turn order.
async fn run_recording_session(
    config: &Config,
    runtime_dir: &Path,
    lock: DictateLock,
    mut ready_pipe: Option<File>,
    args: &DictateStartArgs,
) -> anyhow::Result<()> {
    // 1. Register SIGINT (stop) and SIGTERM (cancel) handlers BEFORE unblocking
    //    them so an instant stop/cancel never terminates the worker unhandled.
    let mut sigint = match signal(SignalKind::interrupt()) {
        Ok(s) => s,
        Err(e) => {
            let err = anyhow::Error::from(e).context("Failed to register SIGINT handler");
            if let Some(ref mut f) = ready_pipe {
                send_ready_err(f, &err);
            }
            return Err(err);
        }
    };
    let mut sigterm = match signal(SignalKind::terminate()) {
        Ok(s) => s,
        Err(e) => {
            let err = anyhow::Error::from(e).context("Failed to register SIGTERM handler");
            if let Some(ref mut f) = ready_pipe {
                send_ready_err(f, &err);
            }
            return Err(err);
        }
    };
    unblock_stop_signals();

    // 2. Start microphone capture immediately so the user can speak right away.
    let mut capture = match audio::create_capture(&config.audio) {
        Ok(c) => c,
        Err(e) => {
            let err = anyhow::Error::from(e).context("Failed to open audio capture device");
            if let Some(ref mut f) = ready_pipe {
                send_ready_err(f, &err);
            }
            return Err(err);
        }
    };
    let _chunk_rx = match capture.start().await {
        Ok(rx) => rx,
        Err(e) => {
            let err = anyhow::Error::from(e).context("Failed to start audio capture");
            if let Some(ref mut f) = ready_pipe {
                send_ready_err(f, &err);
            }
            return Err(err);
        }
    };

    let feedback = if config.audio.feedback.enabled {
        AudioFeedback::new(&config.audio.feedback).ok()
    } else {
        None
    };
    if let Some(ref fb) = feedback {
        fb.play(SoundEvent::RecordingStart);
    }

    // 3. Concurrently load VoxASR + TextProcessor + Vocabularies + VAD on a
    //    background thread while the user speaks.
    let loader_config = config.clone();
    let loader_profile = args.profile.clone();
    let loader_no_vad = args.no_vad;
    let loader_handle = tokio::task::spawn_blocking(move || {
        load_pipeline_blocking(&loader_config, loader_profile.as_deref(), loader_no_vad)
    });

    // 4. Signal parent that recording is live (parent returns exit 0 now).
    send_ready_ok(&mut ready_pipe);

    // 5. Wait for stop (SIGINT), cancel (SIGTERM), or max_duration_secs.
    let max_duration = Duration::from_secs(config.audio.max_duration_secs.max(1) as u64);
    let cancelled = tokio::select! {
        _ = sigint.recv() => {
            tracing::debug!("dictate worker received SIGINT (stop)");
            false
        }
        _ = sigterm.recv() => {
            tracing::debug!("dictate worker received SIGTERM (cancel)");
            true
        }
        _ = tokio::time::sleep(max_duration) => {
            tracing::info!("dictate worker hit max_duration_secs ({}s), stopping", config.audio.max_duration_secs);
            false
        }
    };

    // 6. Stop microphone capture immediately.
    let stop_result = capture.stop().await;

    if cancelled {
        if let Some(ref fb) = feedback {
            fb.play(SoundEvent::Cancelled);
        }
        // Drop dictate.lock immediately without waiting for dictate.turn!
        drop(lock);
        return Ok(());
    }

    if let Some(ref fb) = feedback {
        fb.play(SoundEvent::RecordingStop);
    }

    // 7. Acquire dictate.turn BEFORE releasing dictate.lock so back-to-back
    //    dictations always deliver in spoken order while allowing the next
    //    recording to begin as soon as we hold our turn.
    let turn_dir = runtime_dir.to_path_buf();
    let turn_lock = tokio::task::spawn_blocking(move || TurnLock::acquire(&turn_dir))
        .await
        .context("Turn lock task panicked")?
        .context("Failed to acquire dictate.turn")?;

    // Release dictate.lock now: another recording may start while we finish
    // transcribing and delivering this one.
    drop(lock);

    let mut samples = stop_result.context("Failed to stop audio capture")?;
    if samples.is_empty() {
        tracing::info!("Captured audio is empty, skipping transcription");
        drop(turn_lock);
        return Ok(());
    }

    // 8. Await the background model + TextProcessor loader (normally already
    //    warm by the time the user stops speaking).
    let pipeline = loader_handle
        .await
        .context("Model loader task panicked")??;

    // 9. Run real Voxtype VAD (silence filtering + trailing-silence trimming).
    if let Some(ref vad_init) = pipeline.vad {
        match vad_init.detector.detect(&samples) {
            Ok(result) => {
                tracing::debug!(
                    backend = ?vad_init.backend,
                    has_speech = result.has_speech,
                    speech_secs = result.speech_duration_secs,
                    rms = result.rms_energy,
                    "dictate VAD result"
                );
                if !result.has_speech {
                    tracing::info!("No speech detected by VAD, delivering nothing");
                    drop(turn_lock);
                    return Ok(());
                }
                vad::trim_trailing_silence(&mut samples, &result);
            }
            Err(e) => {
                tracing::warn!("VAD check failed, continuing with transcription: {e}");
            }
        }
    }

    // 10. Transcribe + apply TextProcessor (vocabulary, replacements, ITN,
    //     disfluency cleanup, spoken punctuation).
    let profile_name = args.profile.clone();
    let (raw_text, processed_text, vocabularies) =
        tokio::task::spawn_blocking(move || -> anyhow::Result<(String, String, Vocabularies)> {
            let raw = pipeline
                .transcriber
                .transcribe(&samples)
                .context("Transcription failed")?;
            let detected_lang = pipeline.transcriber.last_detected_language();
            let vocab = pipeline.vocabularies.for_profile(profile_name.as_deref());
            let processed = pipeline
                .text_processor
                .process_recording_with_detected_language(
                    &raw,
                    vocab,
                    true,
                    detected_lang.as_deref(),
                );
            Ok((raw, processed, pipeline.vocabularies))
        })
        .await
        .context("Transcription task panicked")??;

    if !raw_text.trim().is_empty() {
        voxtype::text::learn::record_last_transcript(&raw_text);
    }

    // 11. Apply optional [output.post_process] (or profile post_process_command).
    let final_text = apply_post_processing(
        config,
        args.profile.as_deref(),
        &processed_text,
        vocabularies.for_profile(args.profile.as_deref()),
    )
    .await;

    if final_text.trim().is_empty() {
        tracing::info!("Processed transcript is empty, delivering nothing");
        drop(turn_lock);
        return Ok(());
    }

    // 12. Deliver while still holding dictate.turn so text lands in order.
    let delivery_res = if args.stdout {
        let mut out = std::io::stdout().lock();
        writeln!(out, "{final_text}")
            .and_then(|()| out.flush())
            .map_err(anyhow::Error::from)
    } else if !args.exec.is_empty() {
        deliver_via_exec(&args.exec, &final_text).await
    } else {
        deliver_via_config(config, &final_text).await
    };

    if let Some(ref fb) = feedback {
        if delivery_res.is_ok() {
            fb.play(SoundEvent::TranscriptionComplete);
        } else {
            fb.play(SoundEvent::Error);
        }
    }

    drop(turn_lock);
    delivery_res
}

/// Apply configured post-processing (profile override or `[output.post_process]`).
pub(crate) async fn apply_post_processing(
    config: &Config,
    profile_name: Option<&str>,
    text: &str,
    vocabulary: Option<&Vocabulary>,
) -> String {
    if text.trim().is_empty() {
        return String::new();
    }
    if !config.output.post_process_enabled {
        return text.to_string();
    }

    let profile_pp = profile_name
        .and_then(|name| config.get_profile(name))
        .and_then(|profile| {
            profile.post_process_command.as_ref().map(|cmd| {
                let mut pp = config.output.post_process.clone().unwrap_or_default();
                pp.command = cmd.clone();
                if let Some(ms) = profile.post_process_timeout_ms {
                    pp.timeout_ms = ms;
                }
                pp
            })
        });

    let effective_pp: Option<PostProcessConfig> =
        profile_pp.or_else(|| config.output.post_process.clone());

    let Some(pp_cfg) = effective_pp.filter(|pp| pp.is_active()) else {
        return text.to_string();
    };

    let mut processor = PostProcessor::new(&pp_cfg);
    if let Some(name) = profile_name {
        processor = processor.for_profile(name);
    }
    processor
        .process_with_vocabulary(text, None, vocabulary)
        .await
}

/// Deliver `text` by spawning `exec_args[0]` with `exec_args[1..]` and `text`
/// appended as the final argument (matching `dictate.c`).
async fn deliver_via_exec(exec_args: &[String], text: &str) -> anyhow::Result<()> {
    let (program, rest) = exec_args
        .split_first()
        .ok_or_else(|| anyhow::anyhow!("--exec requires a command"))?;
    let status = tokio::process::Command::new(program)
        .args(rest)
        .arg(text)
        .status()
        .await
        .with_context(|| format!("Failed to execute '{program}'"))?;
    if !status.success() {
        bail!("--exec command '{program}' exited with {status}");
    }
    Ok(())
}

/// Deliver `text` through Voxtype's configured `[output]` driver chain (or
/// atomic file output when `output.mode = "file"`). Shared by `voxtype dictate`
/// and `voxtype transcribe --output`.
pub(crate) async fn deliver_via_config(config: &Config, text: &str) -> anyhow::Result<()> {
    let output_cfg: &OutputConfig = &config.output;

    if output_cfg.mode == OutputMode::File {
        if let Some(path) = output_cfg.file_path.as_deref() {
            if let Some(cmd) = output_cfg.pre_output_command.as_deref() {
                if let Err(e) = output::run_hook(cmd, "pre_output").await {
                    tracing::warn!("{e}");
                }
            }
            let write_res = write_transcription_to_file(path, text, &output_cfg.file_mode).await;
            if let Some(cmd) = output_cfg.post_output_command.as_deref() {
                let outcome = if write_res.is_ok() {
                    output::PostOutputOutcome::Done
                } else {
                    output::PostOutputOutcome::Error
                };
                if let Err(e) = output::run_post_output_hook(cmd, outcome).await {
                    tracing::warn!("{e}");
                }
            }
            write_res
                .with_context(|| format!("Failed to write transcript to {}", path.display()))?;
            return Ok(());
        }
    }

    let chain = output::create_output_chain(output_cfg);
    let options = OutputOptions {
        history_context: None,
        pre_output_command: output_cfg.pre_output_command.as_deref(),
        post_output_command: output_cfg.post_output_command.as_deref(),
        wait_for_modifier_release: output_cfg.wait_for_modifier_release,
        modifier_release_timeout: Duration::from_millis(output_cfg.modifier_release_timeout_ms),
    };
    let (_report, result) = output::output_with_fallback_report(&chain, text, options).await;
    result.map(|_| ()).map_err(anyhow::Error::from)
}

async fn write_transcription_to_file(
    path: &Path,
    text: &str,
    file_mode: &FileMode,
) -> std::io::Result<()> {
    use tokio::io::AsyncWriteExt;

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent).await?;
        }
    }

    let output_text = if text.is_empty() || text.ends_with('\n') {
        text.to_string()
    } else {
        format!("{text}\n")
    };

    match file_mode {
        FileMode::Overwrite => {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "transcription".to_string());
            let mut tmp = path.to_path_buf();
            tmp.set_file_name(format!(".{name}.{}.tmp", std::process::id()));
            tokio::fs::write(&tmp, output_text).await?;
            if let Err(e) = tokio::fs::rename(&tmp, path).await {
                let _ = tokio::fs::remove_file(&tmp).await;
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
            file.flush().await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use voxtype::{Cli, Commands};

    #[test]
    fn cli_parses_dictate_subcommands_and_flags() {
        let cli = Cli::try_parse_from(["voxtype", "dictate", "status", "--json"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Commands::Dictate {
                action: DictateAction::Status { json: true }
            })
        ));

        let cli = Cli::try_parse_from([
            "voxtype",
            "--model",
            "base.en",
            "--language",
            "en",
            "dictate",
            "start",
            "--stdout",
        ])
        .unwrap();
        assert_eq!(cli.model.as_deref(), Some("base.en"));
        assert_eq!(cli.language.as_deref(), Some("en"));
        assert!(matches!(
            cli.command,
            Some(Commands::Dictate {
                action: DictateAction::Start(ref a)
            }) if a.stdout
        ));

        let cli = Cli::try_parse_from([
            "voxtype", "dictate", "toggle", "--exec", "wtype", "-s", "10",
        ])
        .unwrap();
        match cli.command {
            Some(Commands::Dictate {
                action: DictateAction::Toggle(a),
            }) => {
                assert_eq!(a.exec, vec!["wtype", "-s", "10"]);
            }
            _ => panic!("expected Dictate Toggle"),
        }

        let cli = Cli::try_parse_from([
            "voxtype",
            "dictate",
            "start",
            "--output-mode",
            "paste",
            "--no-vad",
        ])
        .unwrap();
        match cli.command {
            Some(Commands::Dictate {
                action: DictateAction::Start(a),
            }) => {
                assert_eq!(a.output_mode, Some(DictateOutputMode::Paste));
                assert!(a.no_vad);
            }
            _ => panic!("expected Dictate Start"),
        }

        // --stdout and --exec must conflict
        assert!(
            Cli::try_parse_from(["voxtype", "dictate", "start", "--stdout", "--exec", "echo"])
                .is_err()
        );

        // Global --oneshot works before or after `record` and `status`
        let cli = Cli::try_parse_from([
            "voxtype",
            "--oneshot",
            "record",
            "toggle",
            "--paste",
            "--model",
            "base.en",
        ])
        .unwrap();
        assert!(cli.oneshot);
        assert!(matches!(
            cli.command,
            Some(Commands::Record {
                action: RecordAction::Toggle { paste: true, .. }
            })
        ));

        let cli =
            Cli::try_parse_from(["voxtype", "record", "--oneshot", "start", "--stdout"]).unwrap();
        assert!(cli.oneshot);
        assert!(matches!(
            cli.command,
            Some(Commands::Record {
                action: RecordAction::Start { stdout: true, .. }
            })
        ));

        let cli =
            Cli::try_parse_from(["voxtype", "--oneshot", "status", "--format", "json"]).unwrap();
        assert!(cli.oneshot);
        assert!(matches!(
            cli.command,
            Some(Commands::Status { ref format, .. }) if format == "json"
        ));
    }

    #[tokio::test]
    async fn deliver_via_exec_passes_transcript_as_final_argument() {
        let dir = tempfile::TempDir::new().unwrap();
        let out_file = dir.path().join("captured.txt");
        let cmd = vec![
            "sh".to_string(),
            "-c".to_string(),
            format!("printf '%s' \"$1\" > {}", out_file.display()),
            "_".to_string(),
        ];
        deliver_via_exec(&cmd, "Hello from zero-daemon voxtype!")
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(&out_file).unwrap(),
            "Hello from zero-daemon voxtype!"
        );
    }

    #[tokio::test]
    async fn deliver_via_config_writes_file_mode_atomically() {
        let dir = tempfile::TempDir::new().unwrap();
        let out_file = dir.path().join("dictation.txt");
        let mut cfg = Config::default();
        cfg.output.mode = OutputMode::File;
        cfg.output.file_path = Some(out_file.clone());
        cfg.output.file_mode = FileMode::Overwrite;

        deliver_via_config(&cfg, "hello world").await.unwrap();
        assert_eq!(std::fs::read_to_string(&out_file).unwrap(), "hello world\n");
    }

    #[tokio::test]
    async fn apply_post_processing_respects_global_off_switch() {
        let mut cfg = Config::default();
        cfg.output.post_process = Some(PostProcessConfig {
            command: "sed 's/^/CLEAN:/'".to_string(),
            timeout_ms: 5000,
            ..Default::default()
        });
        cfg.profiles.insert(
            "code".to_string(),
            voxtype::config::Profile {
                post_process_command: Some("sed 's/^/CODE:/'".to_string()),
                ..Default::default()
            },
        );

        assert_eq!(
            apply_post_processing(&cfg, None, "hello", None).await,
            "CLEAN:hello"
        );
        assert_eq!(
            apply_post_processing(&cfg, Some("code"), "hello", None).await,
            "CODE:hello"
        );

        cfg.output.post_process_enabled = false;
        assert_eq!(
            apply_post_processing(&cfg, None, "hello", None).await,
            "hello"
        );
        assert_eq!(
            apply_post_processing(&cfg, Some("code"), "hello", None).await,
            "hello"
        );
    }
}
