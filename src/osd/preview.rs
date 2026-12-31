//! `voxtype osd preview`: show an OSD on screen without recording.
//!
//! A preview launches the real OSD frontend and feeds it a synthetic,
//! looping waveform in the daemon's own frame format, so what appears is what
//! a recording would draw. It is hermetic by construction:
//!
//! - **No microphone.** Frames come from [`synthetic_frame`]; nothing in this
//!   module opens an audio device (a test pins that).
//! - **No daemon.** The frontend connects to a socket this process owns, in a
//!   private directory. The daemon's `audio.sock` and state file are never
//!   touched, so a running daemon sees no state transition.
//! - **No config reads or writes by the frontend.** Appearance overrides are
//!   applied to an in-memory [`OsdConfig`], written to a throwaway
//!   `config.toml` inside the private directory, and handed to the frontend
//!   with `--config`. The user's own config file is never opened for writing.
//!
//! The private directory lives in the user's runtime directory with mode
//! 0700 and is removed when the [`PreviewSession`] drops.

use std::ffi::OsString;
use std::future::Future;
use std::io;
use std::os::unix::net::UnixListener as StdUnixListener;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::time::Duration;

use serde::de::DeserializeOwned;
use thiserror::Error;
use tokio::io::AsyncWriteExt;
use tokio::net::{UnixListener, UnixStream};

use crate::audio::levels::{AudioFrame, FRAME_HZ};
use crate::config::Config;
use crate::osd::config::{OsdConfig, OsdFrontend, OsdLayout, OsdPaletteSource, OsdPosition};
use crate::osd::frontend::OsdProbe;
use crate::osd::style::RUNTIME_DIR_ENV;

/// Length of the synthetic waveform loop in frames. Every frequency in
/// [`synthetic_frame`] is a whole number of cycles per loop, so the seam is
/// invisible.
pub const LOOP_FRAMES: u32 = 4 * FRAME_HZ;

/// Environment variable the Quickshell and native state readers check before
/// falling back to the daemon's state file.
pub const STATE_FILE_ENV: &str = "VOXTYPE_OSD_STATE_FILE";

/// Set to `1` for a preview's Quickshell instance, which then loads only the
/// OSD surface (see `quickshell/shell.qml`).
pub const PREVIEW_ENV: &str = "VOXTYPE_OSD_PREVIEW";

/// Smallest `sun_path` size across supported platforms, NUL included.
const SOCKET_PATH_LIMIT: usize = 104;

/// How long a frontend gets to exit after SIGTERM before it is killed.
const TERMINATE_GRACE: Duration = Duration::from_secs(2);

/// Environment variables the frontends read through clap or their launcher.
/// A preview strips them so the user's shell cannot override what the preview
/// asked for.
const SCRUBBED_ENV: &[&str] = &[
    "VOXTYPE_CONFIG",
    "VOXTYPE_OSD_SOCKET",
    "VOXTYPE_OSD_WIDTH",
    "VOXTYPE_OSD_HEIGHT",
    "VOXTYPE_OSD_MARGIN",
    "VOXTYPE_OSD_OPACITY",
    "VOXTYPE_OSD_GAIN",
    "VOXTYPE_OSD_PEAK_DECAY",
    "VOXTYPE_OSD_RECONNECT_SECS",
    "VOXTYPE_OSD_STYLE",
    "VOXTYPE_OSD_FRONTEND",
    "VOXTYPE_OSD_SUPERVISED",
    "VOXTYPE_OSD_STYLE_FILE",
    "VOXTYPE_OSD_RUNTIME_DIR",
    "VOXTYPE_OSD_STATE_FILE",
    "VOXTYPE_OSD_PREVIEW",
    "VOXTYPE_AUDIO_BRIDGE_SOCKET",
];

/// Why a preview could not start or finish.
#[derive(Debug, Error)]
pub enum PreviewError {
    #[error("invalid value '{value}' for --{flag}. Expected one of: {expected}")]
    InvalidChoice {
        flag: &'static str,
        value: String,
        expected: String,
    },

    #[error("invalid --{flag}: {reason}")]
    InvalidValue { flag: &'static str, reason: String },

    #[error(
        "the '{binary}' OSD frontend was not found next to voxtype or on PATH.\n  \
         Install it, or pick another frontend with --frontend (gtk4, native, quickshell)."
    )]
    FrontendMissing { binary: &'static str },

    #[error(
        "no OSD frontend can run here ({reason}).\n  \
         Run `voxtype osd preview --probe` for details."
    )]
    NoFrontend { reason: String },

    #[error("could not prepare the preview directory in {dir}: {source}")]
    Prepare { dir: PathBuf, source: io::Error },

    #[error(
        "the preview socket path is too long for a Unix socket ({len} bytes, limit {limit}): {path}\n  \
         Set XDG_RUNTIME_DIR to a shorter directory and try again."
    )]
    SocketPathTooLong {
        path: PathBuf,
        len: usize,
        limit: usize,
    },

    #[error("could not start '{program}': {source}")]
    Spawn { program: PathBuf, source: io::Error },

    #[error("preview failed: {0}")]
    Io(#[from] io::Error),
}

/// Appearance the caller asked to preview. Every field is optional; anything
/// unset keeps the value from the base configuration.
#[derive(Debug, Clone, Default)]
pub struct PreviewOverrides {
    pub frontend: Option<OsdFrontend>,
    pub layout: Option<OsdLayout>,
    pub position: Option<OsdPosition>,
    pub palette: Option<OsdPaletteSource>,
    pub style: Option<String>,
    pub width_px: Option<u32>,
    pub height_px: Option<u32>,
    pub margin_px: Option<u32>,
    pub opacity: Option<f32>,
    pub gain: Option<f32>,
}

impl PreviewOverrides {
    /// The configured style a `--layout` without a style argument sets
    /// aside, so the caller can say why the sample doesn't look like it.
    pub fn style_set_aside_by_layout(&self, osd: &OsdConfig) -> Option<String> {
        if self.layout.is_none() || self.style.is_some() {
            return None;
        }
        if let Some(path) = &osd.plugin_path {
            return Some(path.display().to_string());
        }
        let style = osd.style.trim();
        (!style.is_empty() && style != "default").then(|| style.to_string())
    }

    /// Apply the overrides to an in-memory copy of the `[osd]` section. The
    /// result is shown only by the preview frontend; it is never saved.
    pub fn apply(&self, osd: &mut OsdConfig) -> Result<(), PreviewError> {
        // A preview always draws, even when the user has the OSD disabled.
        osd.enabled = true;

        if let Some(frontend) = self.frontend {
            osd.frontend = frontend;
        }
        if let Some(layout) = self.layout {
            osd.layout = layout;
            // A style package sets its own layout and wins over `layout`,
            // so a configured style would show every requested layout as
            // itself. Without a style argument, preview the layout with the
            // built-in style; `style_set_aside_by_layout` says so.
            if self.style.is_none() {
                osd.style = "default".to_string();
                osd.plugin_path = None;
            }
        }
        if let Some(position) = self.position {
            osd.position = position;
        }
        if let Some(palette) = self.palette {
            osd.palette = Some(palette);
        }
        if let Some(style) = &self.style {
            let style = style.trim();
            if style.is_empty() {
                return Err(PreviewError::InvalidValue {
                    flag: "style",
                    reason: "style name is empty".into(),
                });
            }
            osd.style = style.to_string();
            // plugin_path outranks `style` when the style is resolved, so a
            // configured package would hide the style being previewed.
            osd.plugin_path = None;
        }
        if let Some(width) = self.width_px {
            if width == 0 {
                return Err(PreviewError::InvalidValue {
                    flag: "width-px",
                    reason: "must be greater than 0".into(),
                });
            }
            osd.width_px = width;
        }
        if let Some(height) = self.height_px {
            if height == 0 {
                return Err(PreviewError::InvalidValue {
                    flag: "height-px",
                    reason: "must be greater than 0".into(),
                });
            }
            osd.height_px = height;
        }
        if let Some(margin) = self.margin_px {
            osd.margin_px = margin;
        }
        if let Some(opacity) = self.opacity {
            if !(0.0..=1.0).contains(&opacity) {
                return Err(PreviewError::InvalidValue {
                    flag: "opacity",
                    reason: "must be between 0.0 and 1.0".into(),
                });
            }
            osd.opacity = opacity;
        }
        if let Some(gain) = self.gain {
            if !gain.is_finite() || gain <= 0.0 {
                return Err(PreviewError::InvalidValue {
                    flag: "gain",
                    reason: "must be greater than 0".into(),
                });
            }
            osd.waveform_gain = gain;
        }
        Ok(())
    }
}

/// Parse a kebab-case enum value from a CLI flag.
pub fn parse_choice<T: DeserializeOwned>(
    flag: &'static str,
    value: Option<&str>,
    expected: &[&str],
) -> Result<Option<T>, PreviewError> {
    let Some(value) = value else {
        return Ok(None);
    };
    serde_json::from_value(serde_json::Value::String(value.to_string()))
        .map(Some)
        .map_err(|_| PreviewError::InvalidChoice {
            flag,
            value: value.to_string(),
            expected: expected.join(", "),
        })
}

/// Parse `--frontend`, which also accepts the aliases the config does.
pub fn parse_frontend(value: Option<&str>) -> Result<Option<OsdFrontend>, PreviewError> {
    match value {
        None => Ok(None),
        Some(v) => OsdFrontend::parse_str(v)
            .map(Some)
            .ok_or_else(|| PreviewError::InvalidChoice {
                flag: "frontend",
                value: v.to_string(),
                expected: "auto, gtk4, native, quickshell".into(),
            }),
    }
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// One frame of the synthetic waveform: syllable-paced bursts that swell and
/// fade like speech, with a short silent gap at the loop seam so the idle
/// look is visible too. Deterministic, and identical every [`LOOP_FRAMES`]
/// frames apart from `seq`.
pub fn synthetic_frame(seq: u32) -> AudioFrame {
    use std::f32::consts::{FRAC_PI_2, TAU};

    let phase = (seq % LOOP_FRAMES) as f32 / LOOP_FRAMES as f32;

    // Silent at phase 0, fully open by the middle of the loop.
    let gate = smoothstep(0.02, 0.25, 0.5 - 0.5 * (TAU * phase).cos());
    let syllable = (0.5 + 0.5 * (TAU * 14.0 * phase - FRAC_PI_2).sin()).powf(1.5);
    let phrase = 0.65 + 0.35 * (TAU * 2.0 * phase + 1.0).sin();
    let amplitude = 0.002 + 0.4 * gate * syllable * phrase;

    let min = -amplitude * (0.85 + 0.15 * (TAU * 37.0 * phase).sin());
    let max = amplitude * (0.85 + 0.15 * (TAU * 29.0 * phase).cos());
    let peak = min.abs().max(max.abs());
    let peak_dbfs = if peak <= 1e-6 {
        -120.0
    } else {
        (20.0 * peak.log10()).max(-120.0)
    };

    AudioFrame {
        seq,
        min,
        max,
        peak_dbfs,
    }
}

/// Everything a preview needs on disk, in one private directory.
pub struct PreviewSession {
    dir: tempfile::TempDir,
    config_path: PathBuf,
    socket_path: PathBuf,
    state_path: PathBuf,
}

impl PreviewSession {
    /// Prepare a session in the user's runtime directory.
    pub fn prepare(osd: &OsdConfig) -> Result<(Self, StdUnixListener), PreviewError> {
        Self::prepare_in(&Config::runtime_dir(), osd)
    }

    /// Prepare a session under `parent`: a fresh 0700 directory holding the
    /// throwaway config, the state file and the frame socket. Returns the
    /// bound listener so the socket exists before the frontend starts.
    pub fn prepare_in(
        parent: &Path,
        osd: &OsdConfig,
    ) -> Result<(Self, StdUnixListener), PreviewError> {
        let prepare_err = |source| PreviewError::Prepare {
            dir: parent.to_path_buf(),
            source,
        };
        std::fs::create_dir_all(parent).map_err(prepare_err)?;
        let dir = tempfile::Builder::new()
            .prefix("osd-preview-")
            .tempdir_in(parent)
            .map_err(prepare_err)?;
        // Private like the runtime directory it sits in, whatever the umask.
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))
                .map_err(prepare_err)?;
        }

        let config_path = dir.path().join("config.toml");
        let socket_path = dir.path().join("audio.sock");
        let state_path = dir.path().join("state");

        #[derive(serde::Serialize)]
        struct Doc<'a> {
            osd: &'a OsdConfig,
        }
        let toml = toml::to_string(&Doc { osd }).map_err(|e| {
            PreviewError::Io(io::Error::new(io::ErrorKind::InvalidData, e.to_string()))
        })?;
        std::fs::write(
            &config_path,
            format!(
                "# Throwaway config for `voxtype osd preview`. Never read by the daemon.\n{toml}"
            ),
        )
        .map_err(prepare_err)?;
        // The Quickshell and native frontends draw only while the state reads recording.
        std::fs::write(&state_path, "recording\n").map_err(prepare_err)?;
        // sockaddr_un.sun_path is 108 bytes on Linux (104 on macOS), NUL included.
        let len = socket_path.as_os_str().len();
        if len >= SOCKET_PATH_LIMIT {
            return Err(PreviewError::SocketPathTooLong {
                path: socket_path,
                len,
                limit: SOCKET_PATH_LIMIT - 1,
            });
        }
        let listener = StdUnixListener::bind(&socket_path).map_err(prepare_err)?;

        Ok((
            Self {
                dir,
                config_path,
                socket_path,
                state_path,
            },
            listener,
        ))
    }

    pub fn dir(&self) -> &Path {
        self.dir.path()
    }

    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub fn state_path(&self) -> &Path {
        &self.state_path
    }
}

/// A frontend process to start: program, arguments and environment edits.
#[derive(Debug, Clone)]
pub struct FrontendLaunch {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub env_set: Vec<(OsString, OsString)>,
    pub env_remove: Vec<OsString>,
}

impl FrontendLaunch {
    /// Build the launch for `frontend` so it talks only to `session`.
    ///
    /// The frontend is started directly rather than through the `voxtype-osd`
    /// dispatcher, because the dispatcher substitutes another frontend when
    /// the requested one is missing, and a preview must show the one asked for.
    pub fn new(frontend: OsdFrontend, program: PathBuf, session: &PreviewSession) -> Self {
        let mut args: Vec<OsString> = Vec::new();
        let mut env_set: Vec<(OsString, OsString)> = Vec::new();
        let socket = session.socket_path().as_os_str().to_owned();

        match frontend {
            // `resolve_frontend` never returns Auto; treat it like gtk4.
            OsdFrontend::Gtk4 | OsdFrontend::Auto => {
                args.push("--config".into());
                args.push(session.config_path().as_os_str().to_owned());
                args.push("--socket".into());
                args.push(socket);
            }
            OsdFrontend::Native => {
                args.push("--config".into());
                args.push(session.config_path().as_os_str().to_owned());
                args.push("--socket".into());
                args.push(socket);
                // Native watches the daemon's runtime files (state,
                // recording.json, outcome.json, osd_suppressed) via inotify;
                // point both at the preview session so it stays isolated from
                // any running daemon and draws while the preview runs.
                env_set.push((STATE_FILE_ENV.into(), session.state_path().into()));
                env_set.push((RUNTIME_DIR_ENV.into(), session.dir().into()));
            }
            OsdFrontend::Quickshell => {
                // Stay attached to this process group so it can be stopped.
                args.push("--no-daemonize".into());
                args.push("--config".into());
                args.push(session.config_path().as_os_str().to_owned());
                // QML reads state from a file and audio through the
                // voxtype-audio-bridge sidecar, which qs starts and which
                // inherits this environment.
                env_set.push((STATE_FILE_ENV.into(), session.state_path().into()));
                env_set.push(("VOXTYPE_AUDIO_BRIDGE_SOCKET".into(), socket));
                // Keep the resolved-style JSON out of the live OSD's file.
                env_set.push((RUNTIME_DIR_ENV.into(), session.dir().into()));
                // Show only the OSD: the shell's engine picker and meeting
                // controls follow the live session's flag files.
                env_set.push((PREVIEW_ENV.into(), "1".into()));
            }
        }

        let env_remove = SCRUBBED_ENV
            .iter()
            .filter(|name| !env_set.iter().any(|(k, _)| k == *name))
            .map(OsString::from)
            .collect();

        Self {
            program,
            args,
            env_set,
            env_remove,
        }
    }

    /// The command to run, in its own process group so the whole frontend
    /// (including helpers it starts) can be stopped together.
    pub fn command(&self) -> std::process::Command {
        use std::os::unix::process::CommandExt;

        let mut cmd = std::process::Command::new(&self.program);
        cmd.args(&self.args);
        for name in &self.env_remove {
            cmd.env_remove(name);
        }
        for (key, value) in &self.env_set {
            cmd.env(key, value);
        }
        cmd.stdin(std::process::Stdio::null());
        cmd.process_group(0);
        // The preview stops the frontend's group on every exit it sees, but
        // not on SIGKILL. Have the kernel stop the frontend then too, so a
        // killed settings app never leaves a sample on screen.
        #[cfg(target_os = "linux")]
        // SAFETY: prctl is async-signal-safe and touches only this child.
        unsafe {
            cmd.pre_exec(|| {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        cmd
    }
}

/// The frontend a preview shows, and its binary. `auto` picks what the
/// daemon would show on this system. An explicit frontend is shown as asked
/// or not at all: unlike the `voxtype-osd` launcher, a preview never
/// substitutes another one, since that would misrepresent the choice.
pub fn resolve_frontend(
    frontend: OsdFrontend,
    probe: &dyn OsdProbe,
) -> Result<(OsdFrontend, PathBuf), PreviewError> {
    if frontend == OsdFrontend::Auto {
        let resolution = super::frontend::resolve(OsdFrontend::Auto, probe);
        return match (resolution.active, resolution.path) {
            (Some(active), Some(path)) => Ok((active, path)),
            _ => Err(PreviewError::NoFrontend {
                reason: resolution.reason,
            }),
        };
    }
    let name = frontend.binary_name();
    probe
        .find_voxtype_binary(name)
        .map(|path| (frontend, path))
        .ok_or(PreviewError::FrontendMissing { binary: name })
}

/// Serve the synthetic waveform to every client that connects, one frame per
/// 10 ms, each client starting from the top of the loop. Runs until dropped.
pub async fn serve_frames(listener: StdUnixListener) -> io::Result<()> {
    listener.set_nonblocking(true)?;
    let listener = UnixListener::from_std(listener)?;
    loop {
        let (stream, _) = listener.accept().await?;
        tokio::spawn(stream_to_client(stream));
    }
}

async fn stream_to_client(mut stream: UnixStream) {
    let mut tick = tokio::time::interval(Duration::from_millis(1000 / FRAME_HZ as u64));
    let mut seq: u32 = 0;
    loop {
        tick.tick().await;
        if stream
            .write_all(&synthetic_frame(seq).to_bytes())
            .await
            .is_err()
        {
            return;
        }
        seq = seq.wrapping_add(1);
    }
}

/// How a preview ended.
#[derive(Debug)]
pub enum PreviewExit {
    /// The frontend exited by itself.
    FrontendExited(ExitStatus),
    /// `--duration` elapsed.
    TimedOut,
    /// The interrupt future completed (Ctrl-C or SIGTERM).
    Interrupted,
}

/// Run a preview: serve frames, start the frontend, and wait for it to exit,
/// for `duration` to elapse, or for `interrupt` to complete. The frontend's
/// whole process group is stopped before returning.
pub async fn run_preview(
    launch: &FrontendLaunch,
    listener: StdUnixListener,
    duration: Option<Duration>,
    interrupt: impl Future<Output = ()>,
) -> Result<PreviewExit, PreviewError> {
    let server = tokio::spawn(serve_frames(listener));

    let mut child = match tokio::process::Command::from(launch.command()).spawn() {
        Ok(child) => child,
        Err(source) => {
            server.abort();
            return Err(PreviewError::Spawn {
                program: launch.program.clone(),
                source,
            });
        }
    };
    let pgid = child.id().map(|pid| pid as libc::pid_t);

    let timeout = async {
        match duration {
            Some(d) => tokio::time::sleep(d).await,
            None => std::future::pending().await,
        }
    };
    tokio::pin!(timeout);
    tokio::pin!(interrupt);

    let exit = tokio::select! {
        status = child.wait() => match status {
            Ok(status) => PreviewExit::FrontendExited(status),
            Err(e) => {
                server.abort();
                return Err(PreviewError::Io(e));
            }
        },
        _ = &mut timeout => PreviewExit::TimedOut,
        _ = &mut interrupt => PreviewExit::Interrupted,
    };

    if let Some(pgid) = pgid {
        terminate_group(&mut child, pgid).await;
    }
    server.abort();
    Ok(exit)
}

/// SIGTERM the process group, give it a moment, then SIGKILL whatever is left
/// (a Quickshell OSD also has an audio bridge and a theme follower).
async fn terminate_group(child: &mut tokio::process::Child, pgid: libc::pid_t) {
    // SAFETY: signalling a process group we created; ESRCH is harmless.
    unsafe { libc::kill(-pgid, libc::SIGTERM) };
    let exited = tokio::time::timeout(TERMINATE_GRACE, child.wait())
        .await
        .is_ok();
    if !exited {
        tracing::warn!("OSD preview ignored SIGTERM; killing it");
    }
    // SAFETY: as above. Also reaps helpers that outlived the group leader.
    unsafe { libc::kill(-pgid, libc::SIGKILL) };
    let _ = child.wait().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::levels::FRAME_BYTES;
    use tokio::io::AsyncReadExt;

    fn base_osd() -> OsdConfig {
        OsdConfig::default()
    }

    // ----- synthetic frame source -----

    #[test]
    fn synthetic_frames_are_valid_wire_frames() {
        for seq in 0..LOOP_FRAMES {
            let f = synthetic_frame(seq);
            assert_eq!(f.seq, seq);
            assert!(f.min <= 0.0 && f.max >= 0.0, "seq {seq}: {f:?}");
            assert!(f.min >= -1.0 && f.max <= 1.0, "seq {seq}: {f:?}");
            let peak = f.min.abs().max(f.max.abs());
            assert!(
                (f.peak_dbfs - 20.0 * peak.log10()).abs() < 1e-3,
                "seq {seq}: dBFS does not match peak"
            );
            assert!(f.peak_dbfs <= 0.0 && f.peak_dbfs >= -120.0);
            let wire = f.to_bytes();
            assert_eq!(wire.len(), FRAME_BYTES);
            assert_eq!(AudioFrame::from_bytes(&wire), f);
        }
    }

    #[test]
    fn synthetic_waveform_loops_without_a_seam() {
        for seq in 0..LOOP_FRAMES {
            let a = synthetic_frame(seq);
            let b = synthetic_frame(seq + LOOP_FRAMES);
            assert_eq!((a.min, a.max, a.peak_dbfs), (b.min, b.max, b.peak_dbfs));
        }
        // Neighbouring frames across the seam stay close, so it does not pop.
        let end = synthetic_frame(LOOP_FRAMES - 1);
        let start = synthetic_frame(LOOP_FRAMES);
        assert!((end.max - start.max).abs() < 0.05);
    }

    #[test]
    fn synthetic_waveform_has_speech_and_silence() {
        let levels: Vec<f32> = (0..LOOP_FRAMES)
            .map(|s| synthetic_frame(s).peak_dbfs)
            .collect();
        let loudest = levels.iter().cloned().fold(f32::MIN, f32::max);
        let quietest = levels.iter().cloned().fold(f32::MAX, f32::min);
        assert!(loudest > -15.0, "never gets loud: {loudest}");
        assert!(quietest < -40.0, "never goes quiet: {quietest}");
        // Neither silence nor speech should take over the loop.
        let loud = levels.iter().filter(|l| **l > -30.0).count();
        assert!(loud > LOOP_FRAMES as usize / 3, "only {loud} loud frames");
        assert!(loud < LOOP_FRAMES as usize, "no quiet frames: {loud}");
    }

    #[test]
    fn synthetic_sequence_wraps_without_panicking() {
        let f = synthetic_frame(u32::MAX);
        assert_eq!(f.seq, u32::MAX);
    }

    #[tokio::test]
    async fn frame_server_streams_consecutive_frames() {
        let dir = tempfile::tempdir().unwrap();
        let (session, listener) = PreviewSession::prepare_in(dir.path(), &base_osd()).unwrap();
        let server = tokio::spawn(serve_frames(listener));

        let mut client = UnixStream::connect(session.socket_path()).await.unwrap();
        let mut buf = [0u8; FRAME_BYTES];
        for expected in 0..5u32 {
            tokio::time::timeout(Duration::from_secs(2), client.read_exact(&mut buf))
                .await
                .expect("frame arrived in time")
                .unwrap();
            let frame = AudioFrame::from_bytes(&buf);
            assert_eq!(frame, synthetic_frame(expected));
        }
        server.abort();
    }

    #[tokio::test]
    async fn each_client_starts_at_the_top_of_the_loop() {
        let dir = tempfile::tempdir().unwrap();
        let (session, listener) = PreviewSession::prepare_in(dir.path(), &base_osd()).unwrap();
        let server = tokio::spawn(serve_frames(listener));

        let mut first = UnixStream::connect(session.socket_path()).await.unwrap();
        let mut buf = [0u8; FRAME_BYTES];
        for _ in 0..3 {
            first.read_exact(&mut buf).await.unwrap();
        }
        let mut second = UnixStream::connect(session.socket_path()).await.unwrap();
        second.read_exact(&mut buf).await.unwrap();
        assert_eq!(AudioFrame::from_bytes(&buf).seq, 0);
        server.abort();
    }

    // ----- appearance overrides -----

    #[test]
    fn overrides_replace_only_what_was_given() {
        let mut osd = base_osd();
        osd.width_px = 700;
        osd.position = OsdPosition::TopLeft;
        let overrides = PreviewOverrides {
            layout: Some(OsdLayout::Orb),
            palette: Some(OsdPaletteSource::Fallback),
            style: Some("aegis-hud".into()),
            opacity: Some(0.5),
            ..Default::default()
        };
        overrides.apply(&mut osd).unwrap();

        assert_eq!(osd.layout, OsdLayout::Orb);
        assert_eq!(osd.palette, Some(OsdPaletteSource::Fallback));
        assert_eq!(osd.style, "aegis-hud");
        assert!((osd.opacity - 0.5).abs() < 1e-6);
        // Untouched fields keep the base value.
        assert_eq!(osd.width_px, 700);
        assert_eq!(osd.position, OsdPosition::TopLeft);
        assert_eq!(osd.height_px, base_osd().height_px);
    }

    #[test]
    fn preview_draws_even_when_the_osd_is_disabled() {
        let mut osd = base_osd();
        osd.enabled = false;
        PreviewOverrides::default().apply(&mut osd).unwrap();
        assert!(osd.enabled);
    }

    #[test]
    fn a_layout_without_a_style_sets_the_configured_style_aside() {
        let mut osd = OsdConfig {
            style: "halo".into(),
            ..OsdConfig::default()
        };
        let overrides = PreviewOverrides {
            layout: Some(OsdLayout::Wide),
            ..Default::default()
        };
        assert_eq!(
            overrides.style_set_aside_by_layout(&osd).as_deref(),
            Some("halo")
        );
        overrides.apply(&mut osd).unwrap();
        assert_eq!(osd.layout, OsdLayout::Wide);
        assert_eq!(osd.style, "default");
        assert!(osd.plugin_path.is_none());

        // With the built-in style there is nothing to set aside.
        let osd = OsdConfig::default();
        assert_eq!(overrides.style_set_aside_by_layout(&osd), None);

        // A style argument keeps the style; the package decides the layout.
        let mut osd = OsdConfig {
            style: "halo".into(),
            ..OsdConfig::default()
        };
        let both = PreviewOverrides {
            layout: Some(OsdLayout::Wide),
            style: Some("aegis-hud".into()),
            ..Default::default()
        };
        assert_eq!(both.style_set_aside_by_layout(&osd), None);
        both.apply(&mut osd).unwrap();
        assert_eq!(osd.style, "aegis-hud");
    }

    #[test]
    fn style_override_beats_a_configured_plugin_path() {
        let mut osd = base_osd();
        osd.plugin_path = Some("/home/me/dev/my-style".into());
        PreviewOverrides {
            style: Some("aegis-hud".into()),
            ..Default::default()
        }
        .apply(&mut osd)
        .unwrap();
        assert!(osd.plugin_path.is_none());

        // Without a style override the configured package stays in effect.
        let mut osd = base_osd();
        osd.plugin_path = Some("/home/me/dev/my-style".into());
        PreviewOverrides::default().apply(&mut osd).unwrap();
        assert!(osd.plugin_path.is_some());
    }

    #[test]
    fn invalid_overrides_are_rejected() {
        let bad = |o: PreviewOverrides| o.apply(&mut base_osd()).unwrap_err().to_string();
        assert!(bad(PreviewOverrides {
            opacity: Some(1.5),
            ..Default::default()
        })
        .contains("--opacity"));
        assert!(bad(PreviewOverrides {
            opacity: Some(f32::NAN),
            ..Default::default()
        })
        .contains("--opacity"));
        assert!(bad(PreviewOverrides {
            gain: Some(0.0),
            ..Default::default()
        })
        .contains("--gain"));
        assert!(bad(PreviewOverrides {
            width_px: Some(0),
            ..Default::default()
        })
        .contains("--width-px"));
        assert!(bad(PreviewOverrides {
            height_px: Some(0),
            ..Default::default()
        })
        .contains("--height-px"));
        assert!(bad(PreviewOverrides {
            style: Some("  ".into()),
            ..Default::default()
        })
        .contains("--style"));
    }

    #[test]
    fn cli_choice_lists_match_the_enums() {
        for name in crate::cli::OSD_FRONTENDS {
            assert!(OsdFrontend::parse_str(name).is_some(), "frontend {name}");
        }
        for name in crate::cli::OSD_LAYOUTS {
            parse_choice::<OsdLayout>("layout", Some(name), &[])
                .unwrap_or_else(|e| panic!("layout {name}: {e}"));
        }
        for name in crate::cli::OSD_POSITIONS {
            parse_choice::<OsdPosition>("position", Some(name), &[])
                .unwrap_or_else(|e| panic!("position {name}: {e}"));
        }
        for name in crate::cli::OSD_PALETTES {
            parse_choice::<OsdPaletteSource>("palette", Some(name), &[])
                .unwrap_or_else(|e| panic!("palette {name}: {e}"));
        }
        // And nothing is missing: every enum variant is reachable.
        assert_eq!(crate::cli::OSD_FRONTENDS.len(), 4);
        assert_eq!(crate::cli::OSD_LAYOUTS.len(), 8);
        assert_eq!(crate::cli::OSD_POSITIONS.len(), 6);
        assert_eq!(crate::cli::OSD_PALETTES.len(), 4);
    }

    #[test]
    fn parse_choice_reports_the_allowed_values() {
        let err = parse_choice::<OsdLayout>("layout", Some("round"), crate::cli::OSD_LAYOUTS)
            .unwrap_err()
            .to_string();
        assert!(err.contains("--layout"));
        assert!(err.contains("round"));
        assert!(err.contains("orb"));
        assert_eq!(
            parse_choice::<OsdLayout>("layout", None, &[]).unwrap(),
            None
        );
    }

    #[test]
    fn session_config_round_trips_through_the_real_loader() {
        let dir = tempfile::tempdir().unwrap();
        let mut osd = base_osd();
        PreviewOverrides {
            frontend: Some(OsdFrontend::Quickshell),
            layout: Some(OsdLayout::Tile),
            position: Some(OsdPosition::TopRight),
            palette: Some(OsdPaletteSource::Custom),
            style: Some("aegis-hud".into()),
            width_px: Some(640),
            opacity: Some(0.7),
            gain: Some(4.0),
            ..Default::default()
        }
        .apply(&mut osd)
        .unwrap();
        let (session, _listener) = PreviewSession::prepare_in(dir.path(), &osd).unwrap();

        // The frontends parse this file with the project's own loader.
        let loaded = crate::config::load_config(Some(session.config_path())).unwrap();
        assert_eq!(loaded.osd.frontend, OsdFrontend::Quickshell);
        assert_eq!(loaded.osd.layout, OsdLayout::Tile);
        assert_eq!(loaded.osd.position, OsdPosition::TopRight);
        assert_eq!(loaded.osd.palette, Some(OsdPaletteSource::Custom));
        assert_eq!(loaded.osd.style, "aegis-hud");
        assert_eq!(loaded.osd.width_px, 640);
        assert!((loaded.osd.opacity - 0.7).abs() < 1e-6);
        assert!((loaded.osd.waveform_gain - 4.0).abs() < 1e-6);
        assert!(loaded.osd.enabled);
    }

    // ----- session isolation -----

    #[test]
    fn session_lives_in_a_private_directory_and_cleans_up() {
        use std::os::unix::fs::PermissionsExt;

        let parent = tempfile::tempdir().unwrap();
        let (session, listener) = PreviewSession::prepare_in(parent.path(), &base_osd()).unwrap();
        let dir = session.dir().to_path_buf();

        assert!(dir.starts_with(parent.path()));
        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        for path in [
            session.config_path(),
            session.socket_path(),
            session.state_path(),
        ] {
            assert!(path.starts_with(&dir), "{path:?} escapes the session dir");
            assert!(path.exists(), "{path:?} missing");
        }
        assert_eq!(
            std::fs::read_to_string(session.state_path())
                .unwrap()
                .trim(),
            "recording"
        );

        drop(listener);
        drop(session);
        assert!(!dir.exists(), "session directory was not removed");
    }

    #[test]
    fn session_never_uses_the_daemons_socket_or_state_file() {
        let parent = tempfile::tempdir().unwrap();
        let (session, _l) = PreviewSession::prepare_in(parent.path(), &base_osd()).unwrap();
        assert_ne!(
            session.socket_path(),
            crate::audio::levels::default_socket_path()
        );
        assert_ne!(
            Some(session.state_path().to_path_buf()),
            Config::default().resolve_state_file()
        );
        assert_ne!(
            session.state_path(),
            Config::runtime_dir().join("state").as_path()
        );
    }

    fn launch_for(frontend: OsdFrontend, session: &PreviewSession) -> FrontendLaunch {
        FrontendLaunch::new(frontend, PathBuf::from("/opt/osd"), session)
    }

    fn env_of(launch: &FrontendLaunch) -> Vec<(String, Option<String>)> {
        launch
            .command()
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect()
    }

    fn args_of(launch: &FrontendLaunch) -> Vec<String> {
        launch
            .command()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn gtk_and_native_get_the_session_config_and_socket_as_arguments() {
        let parent = tempfile::tempdir().unwrap();
        let (session, _l) = PreviewSession::prepare_in(parent.path(), &base_osd()).unwrap();
        for frontend in [OsdFrontend::Gtk4, OsdFrontend::Native] {
            let args = args_of(&launch_for(frontend, &session));
            assert_eq!(
                args,
                vec![
                    "--config".to_string(),
                    session.config_path().to_string_lossy().into_owned(),
                    "--socket".to_string(),
                    session.socket_path().to_string_lossy().into_owned(),
                ]
            );
        }
    }

    #[test]
    fn native_gets_private_state_and_runtime_dir_locations() {
        let parent = tempfile::tempdir().unwrap();
        let (session, _l) = PreviewSession::prepare_in(parent.path(), &base_osd()).unwrap();
        let launch = launch_for(OsdFrontend::Native, &session);

        let env = env_of(&launch);
        let set = |key: &str| {
            env.iter()
                .find(|(k, _)| k == key)
                .and_then(|(_, v)| v.clone())
        };
        assert_eq!(
            set(STATE_FILE_ENV).as_deref(),
            Some(session.state_path().to_str().unwrap())
        );
        assert_eq!(
            set(RUNTIME_DIR_ENV).as_deref(),
            Some(session.dir().to_str().unwrap())
        );
        // Gtk4 does not read those env vars and still scrubs them.
        let gtk_env = env_of(&launch_for(OsdFrontend::Gtk4, &session));
        for key in [STATE_FILE_ENV, RUNTIME_DIR_ENV] {
            assert!(
                gtk_env.iter().any(|(k, v)| k == key && v.is_none()),
                "Gtk4 does not scrub {key}"
            );
        }
    }

    #[test]
    fn quickshell_gets_private_state_audio_and_style_locations() {
        let parent = tempfile::tempdir().unwrap();
        let (session, _l) = PreviewSession::prepare_in(parent.path(), &base_osd()).unwrap();
        let launch = launch_for(OsdFrontend::Quickshell, &session);

        let args = args_of(&launch);
        assert!(args.contains(&"--no-daemonize".to_string()));
        let cfg = session.config_path().to_string_lossy().into_owned();
        assert!(args.windows(2).any(|w| w[0] == "--config" && w[1] == cfg));

        let env = env_of(&launch);
        let set = |key: &str| {
            env.iter()
                .find(|(k, _)| k == key)
                .and_then(|(_, v)| v.clone())
        };
        assert_eq!(
            set(STATE_FILE_ENV).as_deref(),
            Some(session.state_path().to_str().unwrap())
        );
        assert_eq!(
            set("VOXTYPE_AUDIO_BRIDGE_SOCKET").as_deref(),
            Some(session.socket_path().to_str().unwrap())
        );
        assert_eq!(
            set(RUNTIME_DIR_ENV).as_deref(),
            Some(session.dir().to_str().unwrap())
        );
    }

    #[test]
    fn user_environment_cannot_override_the_preview() {
        let parent = tempfile::tempdir().unwrap();
        let (session, _l) = PreviewSession::prepare_in(parent.path(), &base_osd()).unwrap();
        for frontend in [
            OsdFrontend::Gtk4,
            OsdFrontend::Native,
            OsdFrontend::Quickshell,
        ] {
            let env = env_of(&launch_for(frontend, &session));
            for name in [
                "VOXTYPE_CONFIG",
                "VOXTYPE_OSD_WIDTH",
                "VOXTYPE_OSD_HEIGHT",
                "VOXTYPE_OSD_MARGIN",
                "VOXTYPE_OSD_GAIN",
                "VOXTYPE_OSD_STYLE",
                "VOXTYPE_OSD_SUPERVISED",
            ] {
                assert!(
                    env.iter().any(|(k, v)| k == name && v.is_none()),
                    "{frontend:?} does not scrub {name}"
                );
            }
        }
    }

    struct FakeProbe {
        installed: Vec<&'static str>,
    }

    impl OsdProbe for FakeProbe {
        fn find_voxtype_binary(&self, name: &str) -> Option<PathBuf> {
            self.installed
                .contains(&name)
                .then(|| PathBuf::from("/opt/voxtype").join(name))
        }
        fn on_path(&self, _name: &str) -> bool {
            false
        }
        fn wayland_session(&self) -> bool {
            true
        }
        fn display_present(&self) -> bool {
            true
        }
        fn missing_libraries(&self, _binary: &Path) -> Vec<String> {
            Vec::new()
        }
    }

    #[test]
    fn explicit_frontend_is_never_substituted() {
        let probe = FakeProbe {
            installed: vec!["voxtype-osd-gtk4"],
        };
        assert_eq!(
            resolve_frontend(OsdFrontend::Gtk4, &probe).unwrap(),
            (
                OsdFrontend::Gtk4,
                PathBuf::from("/opt/voxtype/voxtype-osd-gtk4")
            )
        );
        assert!(matches!(
            resolve_frontend(OsdFrontend::Native, &probe),
            Err(PreviewError::FrontendMissing {
                binary: "voxtype-osd-native"
            })
        ));
    }

    #[test]
    fn auto_previews_what_the_daemon_would_show() {
        // No `qs` on PATH, so auto skips Quickshell for gtk4.
        let probe = FakeProbe {
            installed: vec!["voxtype-osd-quickshell", "voxtype-osd-gtk4"],
        };
        assert_eq!(
            resolve_frontend(OsdFrontend::Auto, &probe).unwrap().0,
            OsdFrontend::Gtk4
        );
        let nothing = FakeProbe { installed: vec![] };
        assert!(matches!(
            resolve_frontend(OsdFrontend::Auto, &nothing),
            Err(PreviewError::NoFrontend { .. })
        ));
    }

    #[test]
    fn an_overlong_socket_path_is_reported_with_a_remedy() {
        let parent = tempfile::tempdir().unwrap();
        let long = parent.path().join("x".repeat(120));
        let err = match PreviewSession::prepare_in(&long, &base_osd()) {
            Err(e) => e.to_string(),
            Ok(_) => panic!("an overlong socket path was accepted"),
        };
        assert!(err.contains("too long"), "{err}");
        assert!(err.contains("XDG_RUNTIME_DIR"), "{err}");
    }

    #[test]
    fn missing_frontend_explains_how_to_recover() {
        // A frontend name that cannot exist anywhere on PATH.
        let err = PreviewError::FrontendMissing {
            binary: "voxtype-osd-gtk4",
        }
        .to_string();
        assert!(err.contains("voxtype-osd-gtk4"));
        assert!(err.contains("--frontend"));
    }

    // ----- no audio device -----

    #[test]
    fn preview_code_never_touches_audio_capture() {
        let source = include_str!("preview.rs");
        let production = source.split("#[cfg(test)]").next().unwrap();
        for forbidden in [
            "cpal",
            "create_capture",
            "AudioCapture",
            "audio::devices",
            "audio::cpal",
        ] {
            assert!(
                !production.contains(forbidden),
                "preview.rs must not reference `{forbidden}`"
            );
        }
        let audio_imports: Vec<&str> = production
            .lines()
            .filter(|l| l.trim_start().starts_with("use crate::audio"))
            .collect();
        assert!(
            audio_imports.iter().all(|l| l.contains("audio::levels::")),
            "only the frame type may come from audio: {audio_imports:?}"
        );
    }

    // ----- end to end with a stand-in frontend -----

    #[cfg(target_os = "linux")]
    mod process {
        use super::*;
        use std::time::Instant;

        fn pid_alive(pid: i32) -> bool {
            match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
                Ok(stat) => !stat
                    .rsplit(')')
                    .next()
                    .map(|rest| rest.trim_start().starts_with('Z'))
                    .unwrap_or(false),
                Err(_) => false,
            }
        }

        /// Wait briefly for a process killed via process-group signal to be
        /// torn down by the kernel (SIGKILL delivery to non-child group
        /// members is asynchronous after `kill(-pgid, SIGKILL)` returns).
        fn wait_pid_gone(pid: i32) -> bool {
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline {
                if !pid_alive(pid) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            !pid_alive(pid)
        }

        fn read_pid(path: &Path) -> i32 {
            for _ in 0..100 {
                if let Ok(s) = std::fs::read_to_string(path) {
                    if let Ok(pid) = s.trim().parse() {
                        return pid;
                    }
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            panic!("{} never written", path.display());
        }

        /// A launch that keeps the session's environment but runs a shell
        /// script in place of a real frontend.
        fn stand_in(session: &PreviewSession, script: &str) -> FrontendLaunch {
            let mut launch =
                FrontendLaunch::new(OsdFrontend::Quickshell, "/bin/sh".into(), session);
            launch.args = vec!["-c".into(), script.into()];
            launch
        }

        #[tokio::test]
        async fn timeout_stops_the_frontend_and_its_helpers_and_cleans_up() {
            let parent = tempfile::tempdir().unwrap();
            let out = tempfile::tempdir().unwrap();
            let (session, listener) =
                PreviewSession::prepare_in(parent.path(), &base_osd()).unwrap();
            let session_dir = session.dir().to_path_buf();
            let leader = out.path().join("leader");
            let helper = out.path().join("helper");
            let env_dump = out.path().join("env");
            let script = format!(
                "env > {env}; sleep 60 & echo $! > {helper}; echo $$ > {leader}; wait",
                env = env_dump.display(),
                helper = helper.display(),
                leader = leader.display(),
            );
            let launch = stand_in(&session, &script);

            let started = Instant::now();
            let exit = run_preview(
                &launch,
                listener,
                Some(Duration::from_millis(400)),
                std::future::pending(),
            )
            .await
            .unwrap();

            assert!(matches!(exit, PreviewExit::TimedOut), "{exit:?}");
            assert!(started.elapsed() < Duration::from_secs(10));
            assert!(wait_pid_gone(read_pid(&leader)), "frontend still running");
            assert!(
                wait_pid_gone(read_pid(&helper)),
                "helper process left behind"
            );

            // The frontend saw only the private locations.
            let env = std::fs::read_to_string(&env_dump).unwrap();
            let line = |key: &str| {
                env.lines()
                    .find_map(|l| l.strip_prefix(&format!("{key}=")))
                    .map(str::to_string)
            };
            let sock = session.socket_path().to_str().unwrap().to_string();
            assert_eq!(line("VOXTYPE_AUDIO_BRIDGE_SOCKET"), Some(sock));
            assert_eq!(
                line(STATE_FILE_ENV),
                Some(session.state_path().to_str().unwrap().to_string())
            );

            drop(session);
            assert!(!session_dir.exists(), "session directory left behind");
        }

        #[tokio::test]
        async fn interrupt_stops_the_frontend() {
            let parent = tempfile::tempdir().unwrap();
            let out = tempfile::tempdir().unwrap();
            let (session, listener) =
                PreviewSession::prepare_in(parent.path(), &base_osd()).unwrap();
            let leader = out.path().join("leader");
            let launch = stand_in(
                &session,
                &format!("echo $$ > {}; exec sleep 60", leader.display()),
            );

            let exit = run_preview(&launch, listener, None, async {
                tokio::time::sleep(Duration::from_millis(300)).await;
            })
            .await
            .unwrap();

            assert!(matches!(exit, PreviewExit::Interrupted), "{exit:?}");
            assert!(!pid_alive(read_pid(&leader)));
        }

        #[tokio::test]
        async fn a_frontend_that_exits_ends_the_preview() {
            let parent = tempfile::tempdir().unwrap();
            let (session, listener) =
                PreviewSession::prepare_in(parent.path(), &base_osd()).unwrap();
            let launch = stand_in(&session, "exit 3");

            let exit = run_preview(&launch, listener, None, std::future::pending())
                .await
                .unwrap();
            match exit {
                PreviewExit::FrontendExited(status) => assert_eq!(status.code(), Some(3)),
                other => panic!("unexpected exit {other:?}"),
            }
        }

        #[tokio::test]
        async fn a_missing_program_is_a_clear_error() {
            let parent = tempfile::tempdir().unwrap();
            let (session, listener) =
                PreviewSession::prepare_in(parent.path(), &base_osd()).unwrap();
            let mut launch = stand_in(&session, "true");
            launch.program = "/nonexistent/voxtype-osd-nope".into();

            let err = run_preview(&launch, listener, None, std::future::pending())
                .await
                .unwrap_err();
            assert!(matches!(err, PreviewError::Spawn { .. }), "{err}");
        }

        #[tokio::test]
        async fn a_preview_leaves_the_users_config_alone() {
            let parent = tempfile::tempdir().unwrap();
            let config_dir = tempfile::tempdir().unwrap();
            let user_config = config_dir.path().join("config.toml");
            let original = "[osd]\nstyle = \"mine\"\nlayout = \"wide\"\n";
            std::fs::write(&user_config, original).unwrap();
            let mtime = std::fs::metadata(&user_config).unwrap().modified().unwrap();
            let config_dir_listing = |dir: &Path| {
                let mut names: Vec<_> = std::fs::read_dir(dir)
                    .unwrap()
                    .flatten()
                    .map(|e| e.file_name())
                    .collect();
                names.sort();
                names
            };
            let listing_before = config_dir_listing(config_dir.path());

            let mut osd = base_osd();
            PreviewOverrides {
                layout: Some(OsdLayout::Orb),
                style: Some("aegis-hud".into()),
                ..Default::default()
            }
            .apply(&mut osd)
            .unwrap();
            let (session, listener) = PreviewSession::prepare_in(parent.path(), &osd).unwrap();
            // The frontend connects and reads frames, like a real one.
            let socket = session.socket_path().to_path_buf();
            let reader = tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let mut client = UnixStream::connect(&socket).await.unwrap();
                let mut buf = [0u8; FRAME_BYTES];
                client.read_exact(&mut buf).await.unwrap();
                AudioFrame::from_bytes(&buf)
            });
            let launch = stand_in(&session, "exec sleep 60");
            let exit = run_preview(
                &launch,
                listener,
                Some(Duration::from_millis(500)),
                std::future::pending(),
            )
            .await
            .unwrap();
            assert!(matches!(exit, PreviewExit::TimedOut));
            assert_eq!(reader.await.unwrap().seq, 0);

            assert_eq!(std::fs::read_to_string(&user_config).unwrap(), original);
            assert_eq!(
                std::fs::metadata(&user_config).unwrap().modified().unwrap(),
                mtime
            );
            assert_eq!(config_dir_listing(config_dir.path()), listing_before);

            // Everything the preview created lived in its session directory,
            // and that directory is gone.
            drop(session);
            assert_eq!(
                std::fs::read_dir(parent.path()).unwrap().count(),
                0,
                "preview left files behind"
            );
        }
    }
}
