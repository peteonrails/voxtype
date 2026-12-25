//! Telling whether a process that left a file behind is still running.
//!
//! Crash detection (the GPU breadcrumb, a meeting's live checkpoint) records
//! the writer's PID. A PID alone can be reused by an unrelated process after
//! the writer dies, so the writer's start time is recorded too, and a
//! process counts as the writer only if both match.

use std::path::Path;

/// A process's start time in clock ticks since boot (field 22 of
/// `/proc/<pid>/stat`), or `None` without `/proc` or such a process.
pub fn start_ticks(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name is in parentheses and may hold spaces.
    let after_name = &stat[stat.rfind(')')? + 1..];
    after_name.split_whitespace().nth(19)?.parse().ok()
}

/// The start time to record for this process.
pub fn own_start_ticks() -> Option<u64> {
    start_ticks(std::process::id())
}

/// Whether `pid` is still the process that started at `start`. Without a
/// recorded start time, any process with that PID counts. Without `/proc`,
/// only whether the PID exists.
pub fn is_alive(pid: u32, start: Option<u64>) -> bool {
    if Path::new("/proc/self/stat").exists() {
        return match (start_ticks(pid), start) {
            (Some(now), Some(then)) => now == then,
            (Some(_), None) => true,
            (None, _) => false,
        };
    }
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn this_process_is_alive_and_a_reused_pid_is_not() {
        let me = std::process::id();
        let start = own_start_ticks().expect("Linux /proc");
        assert!(is_alive(me, Some(start)));
        assert!(is_alive(me, None));
        assert!(!is_alive(me, Some(start + 1)), "same PID, later start");
    }

    #[test]
    fn an_exited_process_is_not_alive() {
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert!(!is_alive(pid, Some(1)));
    }
}
