//! Crash- and zombie-safe single-instance locking and child process reaping.
//!
//! Previously `voxtype.lock` and `menubar.lock` used `pidlock`, which relies on
//! `O_CREAT | O_EXCL` plus `kill(pid, 0)` stale-lock cleanup. On Unix/macOS,
//! `kill(pid, 0)` returns `0` for an unreaped `<defunct>` zombie process, so an
//! exited daemon child left behind a lockfile that appeared live forever and
//! blocked restart (#1316).
//!
//! [`InstanceLock`] pairs an exclusive `flock(2)` on the lockfile (opened with
//! `O_CLOEXEC` so child processes never inherit the lock) with writing the
//! holder's PID into the file. The kernel releases `flock(2)` the instant the
//! process exits — even while it is still an unreaped zombie — so a replacement
//! instance can always acquire the lock immediately.
//!
//! Backwards compatibility: if `flock(2)` succeeds on an existing file that
//! contains a PID written by an older non-`flock` daemon (or a test fixture
//! simulating a running daemon), [`InstanceLock::acquire`] checks whether that
//! PID is a live, non-zombie process before taking over.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::os::unix::io::{AsRawFd, RawFd};
use std::path::{Path, PathBuf};
use std::process::{Child, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Errors returned by [`InstanceLock::acquire`].
#[derive(Debug, thiserror::Error)]
pub enum LockError {
    #[error("Another instance is already running")]
    AlreadyRunning,
    #[error("Lock I/O error: {0}")]
    Io(#[from] io::Error),
}

fn flock_raw(fd: RawFd, operation: libc::c_int) -> io::Result<bool> {
    loop {
        // SAFETY: `fd` is a valid open file descriptor owned by the caller and
        // `flock(2)` takes only integer arguments.
        let rc = unsafe { libc::flock(fd, operation) };
        if rc == 0 {
            return Ok(true);
        }
        let err = io::Error::last_os_error();
        match err.raw_os_error() {
            Some(libc::EINTR) => continue,
            Some(libc::EWOULDBLOCK) => return Ok(false),
            _ => return Err(err),
        }
    }
}

fn unlock(fd: RawFd) {
    // SAFETY: best-effort unlock on a valid open file descriptor.
    let _ = unsafe { libc::flock(fd, libc::LOCK_UN) };
}

fn same_inode(file: &File, path: &Path) -> bool {
    let Ok(fd_meta) = file.metadata() else {
        return false;
    };
    let Ok(path_meta) = std::fs::metadata(path) else {
        return false;
    };
    fd_meta.dev() == path_meta.dev() && fd_meta.ino() == path_meta.ino()
}

fn read_pid_from_file(file: &File) -> Option<i32> {
    let mut buf = [0u8; 64];
    let n = file.read_at(&mut buf, 0).ok()?;
    if n == 0 {
        return None;
    }
    let text = std::str::from_utf8(&buf[..n]).ok()?;
    let pid = text.trim().parse::<i32>().ok()?;
    (pid > 1).then_some(pid)
}

/// Exclusive `flock(2)` guard for single-instance lockfiles (`voxtype.lock`,
/// `menubar.lock`).
///
/// The lock file is opened with `O_CLOEXEC` so child processes spawned by the
/// daemon or launcher never inherit the file descriptor and cannot keep the
/// lock held after the holder exits.
pub struct InstanceLock {
    file: File,
    path: PathBuf,
}

impl InstanceLock {
    /// Acquire an exclusive non-blocking lock on `lock_path` and write the
    /// current process's PID to it.
    ///
    /// Returns [`LockError::AlreadyRunning`] if another live process holds the
    /// lock (either via `flock(2)` or as a live non-zombie legacy PID holder).
    pub fn acquire(lock_path: &Path) -> Result<Self, LockError> {
        if let Some(parent) = lock_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }

        // Loop handles the tiny window where a departing holder unlinks the
        // lockfile between our `open` and `flock` calls.
        for _ in 0..8 {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .mode(0o600)
                .custom_flags(libc::O_CLOEXEC)
                .open(lock_path)?;

            if !flock_raw(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB)? {
                return Err(LockError::AlreadyRunning);
            }

            if !same_inode(&file, lock_path) {
                unlock(file.as_raw_fd());
                continue;
            }

            // Backwards compatibility: a legacy pre-flock daemon (or a test
            // fixture) may have written a live non-zombie PID without taking
            // `flock(2)`. Leave its file untouched and refuse to start.
            // Exited and `<defunct>` zombie processes are NOT live according
            // to `daemon_status::is_running`, so we immediately take over.
            if let Some(existing_pid) = read_pid_from_file(&file) {
                if crate::daemon_status::is_running(existing_pid) {
                    unlock(file.as_raw_fd());
                    return Err(LockError::AlreadyRunning);
                }
                tracing::info!(
                    "Recovering stale lockfile {:?} (PID {} is no longer running)",
                    lock_path,
                    existing_pid
                );
            }

            let payload = format!("{}\n", std::process::id());
            file.write_all_at(payload.as_bytes(), 0)?;
            file.set_len(payload.len() as u64)?;

            return Ok(Self {
                file,
                path: lock_path.to_path_buf(),
            });
        }

        Err(LockError::AlreadyRunning)
    }

    /// Path of the lockfile held by this guard.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        // Remove the path only if it still points at our locked inode, while
        // still holding LOCK_EX so another instance racing in sees the unlink
        // in its `same_inode` check and retries on a fresh file.
        if same_inode(&self.file, &self.path) {
            let _ = std::fs::remove_file(&self.path);
        }
        unlock(self.file.as_raw_fd());
    }
}

/// Probe whether `lock_path` is actively held via `flock(2)` by a live process.
///
/// Returns `false` if the file does not exist, cannot be opened, or is not
/// exclusively locked (including when the former holder exited and became an
/// unreaped zombie, because the kernel drops `flock(2)` on process exit).
pub fn is_locked(lock_path: &Path) -> bool {
    let Ok(file) = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_CLOEXEC)
        .open(lock_path)
    else {
        return false;
    };
    match flock_raw(file.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) {
        Ok(true) => {
            unlock(file.as_raw_fd());
            false
        }
        Ok(false) => true,
        Err(_) => false,
    }
}

/// Remove `lock_path` only if it is NOT held via `flock(2)` and does NOT name
/// a live non-zombie process.
///
/// When `expected_pid` is `Some(pid)`, the file is only removed if it is empty,
/// unreadable as a PID, or matches `pid`, avoiding interference with a
/// replacement process that wrote a new PID.
pub fn remove_stale_if_unlocked(lock_path: &Path, expected_pid: Option<i32>) -> bool {
    let Ok(file) = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_CLOEXEC)
        .open(lock_path)
    else {
        return false;
    };

    let Ok(true) = flock_raw(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) else {
        return false;
    };

    if !same_inode(&file, lock_path) {
        unlock(file.as_raw_fd());
        return false;
    }

    if let Some(pid) = read_pid_from_file(&file) {
        if crate::daemon_status::is_running(pid) {
            unlock(file.as_raw_fd());
            return false;
        }
        if let Some(expected) = expected_pid {
            if pid != expected {
                unlock(file.as_raw_fd());
                return false;
            }
        }
    }

    let removed = std::fs::remove_file(lock_path).is_ok();
    unlock(file.as_raw_fd());
    removed
}

/// Tracks detached child processes spawned by a long-lived launcher (such as
/// `Voxtype.app`'s menu bar process) and reaps exited ones via `try_wait()` so
/// they never accumulate as `<defunct>` zombies.
#[derive(Default)]
pub struct ChildReaper {
    children: Mutex<Vec<Child>>,
}

impl ChildReaper {
    pub fn new() -> Self {
        Self::default()
    }

    /// Start tracking `child` so future [`Self::reap_exited`] calls reap it.
    pub fn track(&self, child: Child) {
        self.children
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(child);
    }

    /// Non-blocking `try_wait()` sweep over all tracked children.
    ///
    /// Returns `(pid, status)` for every child reaped in this call.
    #[allow(
        clippy::zombie_processes,
        reason = "each removed child was already reaped via try_wait()"
    )]
    pub fn reap_exited(&self) -> Vec<(u32, ExitStatus)> {
        let mut guard = self.children.lock().unwrap_or_else(|e| e.into_inner());
        let mut reaped = Vec::new();
        let mut i = 0;
        while i < guard.len() {
            let pid = guard[i].id();
            match guard[i].try_wait() {
                Ok(Some(status)) => {
                    guard.swap_remove(i);
                    reaped.push((pid, status));
                }
                Ok(None) => {
                    i += 1;
                }
                Err(e) => {
                    tracing::debug!("ChildReaper try_wait failed for pid {}: {}", pid, e);
                    guard.swap_remove(i);
                }
            }
        }
        reaped
    }

    /// Number of still-running tracked children.
    pub fn tracked_count(&self) -> usize {
        self.children
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }
}

/// Clean up stale runtime artifacts left by an exited daemon child when no
/// replacement daemon has taken over.
///
/// If a replacement daemon is already alive (for example after macOS
/// Accessibility-granted self-restart), every file is left untouched.
pub fn cleanup_exited_daemon_artifacts(
    runtime_dir: &Path,
    state_file: Option<&Path>,
    exited_pid: Option<i32>,
) {
    if crate::daemon_status::is_daemon_running_in(runtime_dir) {
        return;
    }

    let lock_path = runtime_dir.join("voxtype.lock");
    let _ = remove_stale_if_unlocked(&lock_path, exited_pid);

    for name in [crate::daemon::START_REQUEST_FILE, "cancel"] {
        let _ = std::fs::remove_file(runtime_dir.join(name));
    }

    if let Some(state) = state_file {
        let _ = std::fs::remove_file(state);
    }
}

/// Spawn a lightweight reaper thread that blocks on `child.wait()`, reaps the
/// exited daemon child immediately (preventing `<defunct>` zombies), cleans up
/// stale `start_requested`/state/lock artifacts if no replacement daemon is
/// running, and optionally sets `on_exit` to wake a UI loop.
pub fn spawn_daemon_reaper(
    mut child: Child,
    runtime_dir: PathBuf,
    state_file: Option<PathBuf>,
    on_exit: Option<Arc<AtomicBool>>,
) -> std::thread::JoinHandle<io::Result<ExitStatus>> {
    let pid = child.id();
    std::thread::Builder::new()
        .name(format!("voxtype-reaper-{pid}"))
        .spawn(move || {
            let result = child.wait();
            match &result {
                Ok(status) => {
                    tracing::info!("Reaped daemon child (pid={}) with status: {}", pid, status);
                }
                Err(e) => {
                    tracing::warn!("Failed to wait on daemon child (pid={}): {}", pid, e);
                }
            }
            cleanup_exited_daemon_artifacts(
                &runtime_dir,
                state_file.as_deref(),
                i32::try_from(pid).ok(),
            );
            if let Some(flag) = on_exit {
                flag.store(true, Ordering::SeqCst);
            }
            result
        })
        .expect("failed to spawn daemon reaper thread")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    const ZOMBIE_HELPER_ENV: &str = "VOXTYPE_LOCK_ZOMBIE_HELPER";

    /// Subprocess helper invoked by
    /// `acquire_succeeds_immediately_when_zombie_child_exits_before_reaping`.
    /// Acquires `InstanceLock` at the path in `VOXTYPE_LOCK_ZOMBIE_HELPER`,
    /// writes a readiness marker, then calls `_exit(0)` so `Drop` never runs
    /// and the PID stays on disk while the child becomes an unreaped zombie.
    #[test]
    fn zombie_lock_holder_helper() {
        let Ok(lock_path_str) = std::env::var(ZOMBIE_HELPER_ENV) else {
            return;
        };
        let lock_path = PathBuf::from(&lock_path_str);
        let ready_path = lock_path.with_extension("ready");
        let _lock = InstanceLock::acquire(&lock_path).expect("child should acquire lock");
        std::fs::write(&ready_path, std::process::id().to_string()).unwrap();
        // Skip Drop intentionally to simulate a crash / _exit leaving the
        // lockfile on disk while the kernel releases flock(2) on exit.
        unsafe { libc::_exit(0) };
    }

    #[test]
    fn acquire_and_drop_lifecycle() {
        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join("voxtype.lock");

        assert!(!is_locked(&lock_path));

        {
            let lock = InstanceLock::acquire(&lock_path).expect("first acquire succeeds");
            assert_eq!(lock.path(), lock_path.as_path());
            assert!(is_locked(&lock_path));
            assert_eq!(
                std::fs::read_to_string(&lock_path).unwrap().trim(),
                std::process::id().to_string()
            );

            // Second acquire in the same process must fail because flock(2)
            // tracks open file descriptions independently.
            assert!(matches!(
                InstanceLock::acquire(&lock_path),
                Err(LockError::AlreadyRunning)
            ));
        }

        // Drop removes the file and releases the lock.
        assert!(!lock_path.exists());
        assert!(!is_locked(&lock_path));

        let _lock2 = InstanceLock::acquire(&lock_path).expect("re-acquire after drop succeeds");
        assert!(is_locked(&lock_path));
    }

    #[test]
    fn acquire_succeeds_immediately_when_zombie_child_exits_before_reaping() {
        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join("voxtype.lock");
        let ready_path = lock_path.with_extension("ready");

        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "lock::tests::zombie_lock_holder_helper",
                "--nocapture",
            ])
            .env(ZOMBIE_HELPER_ENV, &lock_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn zombie helper");
        let child_pid = child.id() as i32;

        // Wait until the child acquired the lock and wrote its readiness file.
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ready_path.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(ready_path.exists(), "child did not acquire lock in time");

        // Wait until the child has transitioned to zombie (kernel released
        // flock) WITHOUT calling wait() / try_wait()!
        let deadline = Instant::now() + Duration::from_secs(5);
        while is_locked(&lock_path) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            !is_locked(&lock_path),
            "kernel must release flock as soon as child exits, even while zombie"
        );

        // Confirm the child has exited into zombie state on Linux (not reaped).
        #[cfg(target_os = "linux")]
        {
            let stat_deadline = Instant::now() + Duration::from_secs(2);
            let mut saw_zombie = false;
            while Instant::now() < stat_deadline {
                if let Ok(stat) = std::fs::read_to_string(format!("/proc/{child_pid}/stat")) {
                    if crate::daemon_status::parse_proc_stat_is_zombie(&stat) {
                        saw_zombie = true;
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(saw_zombie, "expected child {child_pid} to be a zombie");
        }

        // On macOS XNU, exit1() closes file descriptors (releasing flock)
        // before setting p_stat = SZOMB, so wait briefly for the zombie
        // transition just as the Linux /proc check above does.
        #[cfg(target_os = "macos")]
        {
            let stat_deadline = Instant::now() + Duration::from_secs(2);
            while crate::daemon_status::is_running(child_pid) && Instant::now() < stat_deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        // The unreaped zombie's PID is still in voxtype.lock, and kill(pid, 0)
        // still returns 0, yet daemon_status and InstanceLock must treat it as
        // dead and immediately allow takeover (#1316).
        assert_eq!(
            std::fs::read_to_string(&lock_path).unwrap().trim(),
            child_pid.to_string()
        );
        assert!(
            !crate::daemon_status::is_running(child_pid),
            "zombie PID must not be considered running"
        );
        assert!(
            !crate::daemon_status::is_daemon_running_in(dir.path()),
            "daemon_status must report zombie daemon as not running"
        );

        let new_lock = InstanceLock::acquire(&lock_path)
            .expect("lock acquisition must succeed immediately over unreaped zombie");
        assert_eq!(
            std::fs::read_to_string(&lock_path).unwrap().trim(),
            std::process::id().to_string()
        );
        assert!(is_locked(&lock_path));
        drop(new_lock);

        // Only now reap the child to keep the test runner clean.
        let status = child.wait().expect("reap zombie helper");
        assert!(status.success());
    }

    #[test]
    fn daemon_reaper_reaps_exited_child_and_clears_start_requested_and_state() {
        let dir = tempfile::tempdir().unwrap();
        let state_file = dir.path().join("state");
        let start_requested = dir.path().join(crate::daemon::START_REQUEST_FILE);
        let lock_path = dir.path().join("voxtype.lock");

        let child = Command::new("true")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn short-lived child");
        let child_pid = child.id();

        std::fs::write(&state_file, "idle\n").unwrap();
        std::fs::write(&start_requested, "123456789\n").unwrap();
        std::fs::write(&lock_path, format!("{child_pid}\n")).unwrap();

        let exited_flag = Arc::new(AtomicBool::new(false));
        let handle = spawn_daemon_reaper(
            child,
            dir.path().to_path_buf(),
            Some(state_file.clone()),
            Some(exited_flag.clone()),
        );

        let status = handle
            .join()
            .expect("reaper thread joined")
            .expect("wait succeeded");
        assert!(status.success());
        assert!(exited_flag.load(Ordering::SeqCst));
        assert!(
            !start_requested.exists(),
            "stale start_requested must be cleared after daemon exit"
        );
        assert!(
            !state_file.exists(),
            "stale state file must be cleared after daemon exit"
        );
        assert!(
            !lock_path.exists(),
            "unlocked stale voxtype.lock must be cleared after daemon exit"
        );

        // Confirm the child was actually reaped (not left as a zombie).
        #[cfg(target_os = "linux")]
        assert!(
            !std::path::Path::new(&format!("/proc/{child_pid}")).exists(),
            "reaped child must no longer exist in /proc"
        );
    }

    #[test]
    fn daemon_reaper_preserves_files_when_replacement_daemon_is_running() {
        let dir = tempfile::tempdir().unwrap();
        let state_file = dir.path().join("state");
        let start_requested = dir.path().join(crate::daemon::START_REQUEST_FILE);
        let lock_path = dir.path().join("voxtype.lock");

        // A live replacement daemon holds the lock.
        let _replacement_lock = InstanceLock::acquire(&lock_path).unwrap();
        std::fs::write(&state_file, "idle\n").unwrap();
        std::fs::write(&start_requested, "999\n").unwrap();

        cleanup_exited_daemon_artifacts(dir.path(), Some(&state_file), Some(99999999));

        assert!(lock_path.exists(), "replacement lock must stay");
        assert!(state_file.exists(), "replacement state must stay");
        assert!(
            start_requested.exists(),
            "replacement start_requested must stay"
        );
    }

    #[test]
    fn child_reaper_reaps_exited_children() {
        let reaper = ChildReaper::new();
        let mut expected_pids = Vec::new();
        for _ in 0..3 {
            let child = Command::new("true")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn true");
            expected_pids.push(child.id());
            reaper.track(child);
        }
        assert_eq!(reaper.tracked_count(), 3);

        let mut reaped_pids = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while reaper.tracked_count() > 0 && Instant::now() < deadline {
            for (pid, status) in reaper.reap_exited() {
                assert!(status.success());
                reaped_pids.push(pid);
            }
            if reaper.tracked_count() > 0 {
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        expected_pids.sort();
        reaped_pids.sort();
        assert_eq!(reaper.tracked_count(), 0);
        assert_eq!(reaped_pids, expected_pids);
    }

    #[test]
    fn o_cloexec_prevents_child_process_from_inheriting_lock() {
        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join("voxtype.lock");

        let lock = InstanceLock::acquire(&lock_path).unwrap();
        let mut child = Command::new("sleep")
            .arg("5")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn sleep");

        // Drop the parent's lock while the child is still running.
        drop(lock);

        // If O_CLOEXEC were missing, the still-running child would hold the
        // flock open and this acquisition would fail.
        let lock2 =
            InstanceLock::acquire(&lock_path).expect("child must not inherit flock fd across exec");
        drop(lock2);

        let _ = child.kill();
        let _ = child.wait();
    }
}
