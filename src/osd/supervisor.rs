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

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::process::Command;
use tokio::task::JoinHandle;

use super::config::OsdFrontend;

const OSD_BINARY: &str = "voxtype-osd";
const RESTART_MIN: Duration = Duration::from_secs(1);
const RESTART_MAX: Duration = Duration::from_secs(30);
const HEALTHY_RUN: Duration = Duration::from_secs(60);
/// Runs shorter than this count as immediate startup crashes (matches
/// Quickshell's own 10-second crash-loop threshold).
const SHORT_RUN_THRESHOLD: Duration = Duration::from_secs(10);
/// Stop respawning after this many consecutive immediate startup crashes,
/// regardless of exponential backoff sleep time between attempts (#1282).
const CONSECUTIVE_FAIL_LIMIT: u32 = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
enum WaylandDisplayState {
    /// Inherited `WAYLAND_DISPLAY` is connectable (or cannot be resolved
    /// locally); leave it untouched.
    InheritedLive,
    /// Inherited `WAYLAND_DISPLAY` is missing or dead, and a live `wayland-N`
    /// socket was found in `XDG_RUNTIME_DIR`.
    Override(String),
    /// No connectable Wayland socket is available right now.
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RestartDecision {
    Retry { sleep: Duration },
    GiveUp { consecutive_fails: u32 },
}

/// Tracks restart backoff and consecutive immediate-crash failures across
/// supervised OSD launches.
#[derive(Debug)]
struct RestartPolicy {
    backoff: Duration,
    consecutive_short_fails: u32,
}

impl RestartPolicy {
    fn new() -> Self {
        Self {
            backoff: RESTART_MIN,
            consecutive_short_fails: 0,
        }
    }

    fn record_exit(&mut self, ran_for: Duration) -> RestartDecision {
        if ran_for >= HEALTHY_RUN {
            self.backoff = RESTART_MIN;
            self.consecutive_short_fails = 0;
        } else if ran_for < SHORT_RUN_THRESHOLD {
            self.consecutive_short_fails += 1;
            if self.consecutive_short_fails >= CONSECUTIVE_FAIL_LIMIT {
                return RestartDecision::GiveUp {
                    consecutive_fails: self.consecutive_short_fails,
                };
            }
        } else {
            self.consecutive_short_fails = 0;
        }

        let sleep = self.backoff;
        self.backoff = (self.backoff * 2).min(RESTART_MAX);
        RestartDecision::Retry { sleep }
    }
}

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

/// Whether `frontend` can run on X11 when no live Wayland socket exists.
fn can_run_without_wayland(frontend: Option<OsdFrontend>, x11_display: Option<&OsStr>) -> bool {
    let has_x11 = x11_display.is_some_and(|d| !d.is_empty());
    has_x11 && matches!(frontend, Some(OsdFrontend::Native))
}

async fn supervise(frontend: Option<OsdFrontend>) {
    let mut policy = RestartPolicy::new();
    let mut wait_backoff = RESTART_MIN;
    let mut waiting_for_display = false;

    loop {
        let env_display = std::env::var_os("WAYLAND_DISPLAY");
        let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR");
        let x11_display = std::env::var_os("DISPLAY");

        let wayland_state = resolve_wayland_display(
            env_display.as_deref(),
            runtime_dir.as_deref().map(Path::new),
        );

        // Do not spawn a Wayland OSD frontend while no Wayland socket accepts
        // connections (e.g. after a compositor crash): Qt/Quickshell aborts
        // with SIGABRT and dumps core on every launch (#1282). Wait cleanly
        // until a live compositor socket appears.
        if wayland_state == WaylandDisplayState::Unavailable
            && !can_run_without_wayland(frontend, x11_display.as_deref())
        {
            if !waiting_for_display {
                tracing::info!(
                    "Wayland display is unavailable; waiting for a live compositor socket before launching OSD"
                );
                waiting_for_display = true;
            }
            tokio::time::sleep(wait_backoff).await;
            wait_backoff = (wait_backoff * 2).min(RESTART_MAX);
            continue;
        }

        if waiting_for_display {
            tracing::info!("Wayland display is available again; launching OSD");
            waiting_for_display = false;
            wait_backoff = RESTART_MIN;
        }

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
        // has no WAYLAND_DISPLAY, and a compositor restart can replace the
        // socket with a new `wayland-N` name while leaving the old socket
        // file behind on disk (#745, #1282). Point the OSD at the live
        // socket we verified above.
        if let WaylandDisplayState::Override(socket) = wayland_state {
            cmd.env("WAYLAND_DISPLAY", socket);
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

        match policy.record_exit(ran_for) {
            RestartDecision::Retry { sleep } => {
                tokio::time::sleep(sleep).await;
            }
            RestartDecision::GiveUp { consecutive_fails } => {
                tracing::error!(
                    "OSD child crashed {} times in a row (each under {:?}). Giving up — \
                     check that the OSD frontend runs (`voxtype setup osd --status`) and \
                     that the [osd] config is valid. The daemon will keep running.",
                    consecutive_fails,
                    SHORT_RUN_THRESHOLD
                );
                return;
            }
        }
    }
}

/// Inspect the inherited `WAYLAND_DISPLAY` and `XDG_RUNTIME_DIR` to determine
/// whether a live Wayland compositor socket is reachable.
///
/// Unlike a plain `Path::exists()` check, this tests whether the Unix socket
/// actually accepts connections so stale `wayland-N` files left behind by a
/// crashed compositor are skipped in favour of the new compositor's socket
/// (#1282).
fn resolve_wayland_display(
    env_display: Option<&OsStr>,
    runtime_dir: Option<&Path>,
) -> WaylandDisplayState {
    if let Some(display) = env_display.filter(|v| !v.is_empty()) {
        let display_path = Path::new(display);
        let socket_path = if display_path.is_absolute() {
            Some(display_path.to_path_buf())
        } else {
            runtime_dir.map(|dir| dir.join(display_path))
        };
        if socket_path.is_none_or(|p| super::frontend::wayland_socket_is_live(&p)) {
            return WaylandDisplayState::InheritedLive;
        }
    }
    match runtime_dir.and_then(super::frontend::live_wayland_socket_in) {
        Some(socket) => WaylandDisplayState::Override(socket),
        None => WaylandDisplayState::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::net::UnixListener;
    use tempfile::tempdir;

    #[cfg(unix)]
    #[test]
    fn resolve_wayland_display_discovers_live_socket_when_unset() {
        let dir = tempdir().unwrap();
        let _listener = UnixListener::bind(dir.path().join("wayland-1")).unwrap();
        assert_eq!(
            resolve_wayland_display(None, Some(dir.path())),
            WaylandDisplayState::Override("wayland-1".to_string())
        );
        assert_eq!(
            resolve_wayland_display(Some(OsStr::new("")), Some(dir.path())),
            WaylandDisplayState::Override("wayland-1".to_string())
        );
    }

    #[cfg(unix)]
    #[test]
    fn resolve_wayland_display_keeps_live_env_socket() {
        let dir = tempdir().unwrap();
        let _l1 = UnixListener::bind(dir.path().join("wayland-1")).unwrap();
        let _l2 = UnixListener::bind(dir.path().join("wayland-2")).unwrap();
        assert_eq!(
            resolve_wayland_display(Some(OsStr::new("wayland-2")), Some(dir.path())),
            WaylandDisplayState::InheritedLive
        );
    }

    #[cfg(unix)]
    #[test]
    fn resolve_wayland_display_skips_stale_socket_left_on_disk_after_crash() {
        let dir = tempdir().unwrap();
        // Simulate a crashed compositor that left wayland-1 behind on disk
        // (ECONNREFUSED) while the new compositor listens on wayland-2 (#1282).
        let dead_path = dir.path().join("wayland-1");
        let dead_listener = UnixListener::bind(&dead_path).unwrap();
        drop(dead_listener);
        assert!(dead_path.exists());

        let _live_listener = UnixListener::bind(dir.path().join("wayland-2")).unwrap();
        assert_eq!(
            resolve_wayland_display(Some(OsStr::new("wayland-1")), Some(dir.path())),
            WaylandDisplayState::Override("wayland-2".to_string())
        );
    }

    #[cfg(unix)]
    #[test]
    fn resolve_wayland_display_reports_unavailable_when_only_stale_socket_exists() {
        let dir = tempdir().unwrap();
        let dead_path = dir.path().join("wayland-1");
        let dead_listener = UnixListener::bind(&dead_path).unwrap();
        drop(dead_listener);
        assert!(dead_path.exists());

        assert_eq!(
            resolve_wayland_display(Some(OsStr::new("wayland-1")), Some(dir.path())),
            WaylandDisplayState::Unavailable
        );
    }

    #[test]
    fn resolve_wayland_display_returns_unavailable_when_no_socket_exists() {
        let dir = tempdir().unwrap();
        // Plain non-socket file must not be treated as a live compositor.
        fs::write(dir.path().join("wayland-1"), "").unwrap();
        assert_eq!(
            resolve_wayland_display(Some(OsStr::new("wayland-1")), Some(dir.path())),
            WaylandDisplayState::Unavailable
        );
    }

    #[test]
    fn restart_policy_gives_up_even_after_a_long_healthy_run() {
        // Reproduces #1282: after a healthy run (>= 60s), exponential backoff
        // used to outgrow the 5s rapid-fail window, resetting the counter to 0
        // and looping every 30s forever.
        let mut policy = RestartPolicy::new();
        assert_eq!(
            policy.record_exit(Duration::from_secs(3600)),
            RestartDecision::Retry {
                sleep: Duration::from_secs(1)
            }
        );

        let mut decisions = Vec::new();
        for _ in 0..CONSECUTIVE_FAIL_LIMIT {
            decisions.push(policy.record_exit(Duration::from_millis(150)));
        }
        assert_eq!(
            decisions.last(),
            Some(&RestartDecision::GiveUp {
                consecutive_fails: CONSECUTIVE_FAIL_LIMIT
            })
        );
    }

    #[test]
    fn restart_policy_resets_counter_after_healthy_run() {
        let mut policy = RestartPolicy::new();
        for _ in 0..(CONSECUTIVE_FAIL_LIMIT - 1) {
            assert!(matches!(
                policy.record_exit(Duration::from_millis(200)),
                RestartDecision::Retry { .. }
            ));
        }
        assert_eq!(
            policy.record_exit(HEALTHY_RUN),
            RestartDecision::Retry { sleep: RESTART_MIN }
        );
        // Should allow another full sequence of failures before giving up.
        assert_eq!(
            policy.record_exit(Duration::from_millis(200)),
            RestartDecision::Retry {
                sleep: Duration::from_secs(2)
            }
        );
    }

    #[test]
    fn x11_fallback_only_applies_to_native_frontend() {
        assert!(can_run_without_wayland(
            Some(OsdFrontend::Native),
            Some(OsStr::new(":0"))
        ));
        assert!(!can_run_without_wayland(
            Some(OsdFrontend::Quickshell),
            Some(OsStr::new(":0"))
        ));
        assert!(!can_run_without_wayland(
            Some(OsdFrontend::Gtk4),
            Some(OsStr::new(":0"))
        ));
        assert!(!can_run_without_wayland(None, Some(OsStr::new(":0"))));
        assert!(!can_run_without_wayland(Some(OsdFrontend::Native), None));
    }
}
