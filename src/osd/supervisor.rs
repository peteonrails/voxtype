//! Daemon-side supervisor for the OSD frontend.
//!
//! When `[osd] enabled = true`, the daemon spawns `voxtype-osd` as a child
//! process and keeps it running for the lifetime of the daemon. The OSD
//! frontend connects to the level socket the daemon owns, so spawning the
//! child after the socket is bound avoids a startup race where the
//! frontend hits ENOENT and waits its full reconnect interval.
//!
//! Restart policy: respawn with exponential backoff (1s → 30s cap), reset
//! to 1s after any run that lasted >60s. Three rapid back-to-back failures
//! suggest the binary is broken or missing — log a clear error and stop
//! retrying so the daemon doesn't busy-loop.
//!
//! On shutdown, drop the supervisor handle. `tokio::process::Command` with
//! `kill_on_drop(true)` sends SIGKILL to the child when the parent task is
//! aborted, which is fine for the OSD: it owns no daemon-shared state and
//! the frontend's own `--reconnect-secs` loop handles a clean re-attach
//! after `systemctl --user restart voxtype`.
//!
//! ### `VOXTYPE_OSD_SUPERVISED`
//!
//! We set `VOXTYPE_OSD_SUPERVISED=1` on the child's environment so the
//! dispatcher (`voxtype-osd`) knows it was spawned by the daemon rather
//! than invoked interactively. When dispatching to the Quickshell
//! launcher the dispatcher then appends `--no-daemonize`, which tells
//! the launcher to skip `qs -d`. Without this, qs would fork off into
//! its own session, the supervisor's child slot would exit immediately,
//! `kill_on_drop` would have nothing to kill, and the supervisor would
//! respawn in a loop thinking the child died (see issue #395).

use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio::process::Command;
use tokio::task::JoinHandle;

use super::config::OsdFrontend;

const OSD_BINARY: &str = "voxtype-osd";
const RESTART_MIN: Duration = Duration::from_secs(1);
const RESTART_MAX: Duration = Duration::from_secs(30);
const HEALTHY_RUN: Duration = Duration::from_secs(60);
const RAPID_FAIL_THRESHOLD: u32 = 3;
const RAPID_FAIL_WINDOW: Duration = Duration::from_secs(5);

fn resolve_osd_binary() -> PathBuf {
    super::frontend::packaged_binary(OSD_BINARY).unwrap_or_else(|| PathBuf::from(OSD_BINARY))
}

/// Spawn a tokio task that supervises `voxtype-osd`. The returned handle's
/// drop kills the child via `kill_on_drop`. Holding the handle keeps the
/// supervisor alive for the daemon's lifetime.
///
/// `frontend` is passed to the launcher as `--frontend`: the daemon sets it
/// when it resolved `auto` itself, so the launcher runs the same frontend
/// the daemon logged and published. `None` leaves the choice to the
/// launcher, which is how explicit frontends have always been handled.
pub fn spawn(frontend: Option<OsdFrontend>) -> JoinHandle<()> {
    tokio::spawn(supervise(frontend))
}

async fn supervise(frontend: Option<OsdFrontend>) {
    let mut backoff = RESTART_MIN;
    let mut rapid_fails: u32 = 0;
    let mut rapid_window_start = Instant::now();

    loop {
        let started = Instant::now();
        let osd_binary = resolve_osd_binary();
        let mut cmd = Command::new(&osd_binary);
        cmd.kill_on_drop(true);
        if let Some(f) = frontend {
            cmd.args(["--frontend", f.as_str()]);
        }
        // Tell the dispatcher this child is supervised. The dispatcher
        // uses this to suppress qs's daemonize fork when handing off to
        // the Quickshell launcher (otherwise kill_on_drop has nothing
        // to kill — see #395).
        cmd.env("VOXTYPE_OSD_SUPERVISED", "1");
        // A daemon started before the compositor exported its environment
        // has no WAYLAND_DISPLAY, and libwayland would then try wayland-0,
        // which Hyprland often doesn't use. Point the OSD at the socket the
        // frontend resolver found.
        if std::env::var_os("WAYLAND_DISPLAY").is_none_or(|v| v.is_empty()) {
            if let Some(socket) = std::env::var_os("XDG_RUNTIME_DIR")
                .and_then(|d| super::frontend::wayland_socket_in(std::path::Path::new(&d)))
            {
                cmd.env("WAYLAND_DISPLAY", socket);
            }
        }

        // Ensure the OSD child exits even if the daemon is SIGKILLed or crashes,
        // so orphaned pills do not stack up across restarts (#922).
        #[cfg(target_os = "linux")]
        {
            let parent_pid = unsafe { libc::getpid() };
            unsafe {
                cmd.pre_exec(move || {
                    if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    if libc::getppid() != parent_pid {
                        libc::_exit(0);
                    }
                    Ok(())
                });
            }
        }

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!(
                    "Failed to spawn `{}`: {}. OSD will not be displayed. \
                     Install the OSD frontend or set `[osd] enabled = false`.",
                    osd_binary.display(),
                    e
                );
                return;
            }
        };

        tracing::info!("OSD child started (pid {:?})", child.id());

        let exit = match child.wait().await {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("OSD child wait error: {}", e);
                return;
            }
        };

        let ran_for = started.elapsed();
        tracing::info!("OSD child exited: status={} ran_for={:?}", exit, ran_for);

        if ran_for >= HEALTHY_RUN {
            backoff = RESTART_MIN;
            rapid_fails = 0;
        } else {
            if rapid_window_start.elapsed() > RAPID_FAIL_WINDOW {
                rapid_fails = 0;
                rapid_window_start = Instant::now();
            }
            rapid_fails += 1;
            if rapid_fails >= RAPID_FAIL_THRESHOLD {
                tracing::error!(
                    "OSD child exited {} times within {:?}. Giving up — check that \
                     the OSD frontend runs (`voxtype setup osd --status`) and that \
                     the [osd] config is valid. The daemon will keep running.",
                    rapid_fails,
                    RAPID_FAIL_WINDOW
                );
                return;
            }
        }

        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(RESTART_MAX);
    }
}
