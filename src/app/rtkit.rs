//! Disable PipeWire realtime scheduling for this process on Linux (#635).
//!
//! Voxtype captures audio through cpal -> ALSA -> pipewire-alsa -> libpipewire.
//! By default, libpipewire loads `libpipewire-module-rt`, which asks rtkit (or
//! xdg-desktop-portal) to promote the PipeWire data-loop thread to `SCHED_FIFO`
//! with a hard `RLIMIT_RTTIME` cap (typically 200ms). Under memory pressure, a
//! page-in from swap inside the capture thread stalls past that cap and the
//! kernel kills the entire daemon with an uncatchable `SIGKILL` and no log.
//!
//! Dictation capture buffers audio for offline or streaming transcription and
//! does not need realtime scheduling. Must be called before spawning threads.

/// Prevent `libpipewire-module-rt` from acquiring realtime scheduling via
/// rtkit, xdg-desktop-portal, or direct `RLIMIT_RTPRIO` privileges.
#[cfg(target_os = "linux")]
pub(crate) fn disable_realtime_scheduling() {
    if std::env::var_os("DISABLE_RTKIT").is_none() {
        std::env::set_var("DISABLE_RTKIT", "1");
    }

    let limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    unsafe {
        let _ = libc::setrlimit(libc::RLIMIT_RTPRIO, &limit);
    }
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn disable_realtime_scheduling() {}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn disable_realtime_scheduling_sets_env_and_zeroes_rtprio() {
        disable_realtime_scheduling();

        assert_eq!(std::env::var("DISABLE_RTKIT").as_deref(), Ok("1"));

        let mut limit = libc::rlimit {
            rlim_cur: 99,
            rlim_max: 99,
        };
        let rc = unsafe { libc::getrlimit(libc::RLIMIT_RTPRIO, &mut limit) };
        assert_eq!(rc, 0, "getrlimit(RLIMIT_RTPRIO) failed");
        assert_eq!(limit.rlim_cur, 0);
        assert_eq!(limit.rlim_max, 0);
    }
}
