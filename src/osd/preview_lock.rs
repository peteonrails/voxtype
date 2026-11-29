//! One OSD sample per user: `voxtype osd preview` replaces a sample already
//! on screen, and `voxtype osd preview --stop` dismisses it.
//!
//! The running preview holds an exclusive `flock` on
//! `$XDG_RUNTIME_DIR/voxtype/osd-preview.lock` and publishes its PID in
//! `osd-preview.pid` beside it. A new preview, or `--stop`, signals that PID
//! with SIGTERM and waits for the lock to come free. The lock file is never
//! unlinked, so two contenders can never lock different inodes during a
//! handover. A PID file whose lock is free is stale and is never signalled,
//! since the kernel may have reused that PID for an unrelated process.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{bail, Context};

/// How long a replaced or stopped preview gets to exit. It stops its
/// frontend's process group with SIGTERM, then SIGKILL after two seconds,
/// so this leaves room for both.
const RELEASE_TIMEOUT: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(25);

/// Daemon states during which a preview must not start, and which end a
/// preview already on screen: the real OSD is showing then.
pub const BUSY_STATES: &[&str] = &["recording", "streaming", "transcribing"];

/// Where the preview lock and PID live.
#[derive(Debug, Clone)]
pub struct PreviewPaths {
    pub lock: PathBuf,
    pub pid: PathBuf,
}

impl PreviewPaths {
    /// The paths under the daemon's runtime directory.
    pub fn discover() -> Self {
        Self::under(&crate::config::Config::runtime_dir())
    }

    pub fn under(runtime_dir: &Path) -> Self {
        Self {
            lock: runtime_dir.join("osd-preview.lock"),
            pid: runtime_dir.join("osd-preview.pid"),
        }
    }

    fn open_lock(&self) -> anyhow::Result<File> {
        if let Some(parent) = self.lock.parent() {
            fs::create_dir_all(parent)?;
        }
        OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&self.lock)
            .with_context(|| format!("failed to open the preview lock {}", self.lock.display()))
    }
}

/// Held for as long as this process owns the on-screen sample.
pub struct PreviewLease {
    lock: File,
    pid_path: PathBuf,
    owner: i32,
}

impl PreviewLease {
    /// Take ownership of the sample, stopping a preview that holds it.
    pub async fn acquire(paths: &PreviewPaths) -> anyhow::Result<Self> {
        let lock = paths.open_lock()?;
        if try_lock(&lock)? {
            return Self::finish(lock, &paths.pid);
        }
        // A new holder takes the lock just before it writes its PID. Let that
        // handover settle, then look again, so a previous holder's PID is
        // never mistaken for the current owner's.
        tokio::time::sleep(POLL_INTERVAL).await;
        if try_lock(&lock)? {
            return Self::finish(lock, &paths.pid);
        }
        let old = read_pid(&paths.pid)
            .context("another OSD preview holds the lock, but its PID file is missing")?;
        terminate(old)?;
        if wait_for_lock(&lock).await? {
            return Self::finish(lock, &paths.pid);
        }
        bail!("the previous OSD preview did not exit; run `voxtype osd preview --stop`")
    }

    fn finish(lock: File, pid_path: &Path) -> anyhow::Result<Self> {
        let owner = std::process::id() as i32;
        write_pid(pid_path, owner)?;
        Ok(Self {
            lock,
            pid_path: pid_path.to_path_buf(),
            owner,
        })
    }
}

impl Drop for PreviewLease {
    fn drop(&mut self) {
        if read_pid(&self.pid_path) == Some(self.owner) {
            let _ = fs::remove_file(&self.pid_path);
        }
        // SAFETY: the fd belongs to `self.lock`, which is still open.
        unsafe { libc::flock(self.lock.as_raw_fd(), libc::LOCK_UN) };
    }
}

/// Dismiss the sample on screen. `Ok(false)` when there was none.
pub async fn stop(paths: &PreviewPaths) -> anyhow::Result<bool> {
    let lock = paths.open_lock()?;
    if try_lock(&lock)? || {
        tokio::time::sleep(POLL_INTERVAL).await;
        try_lock(&lock)?
    } {
        // Nobody holds the lock, so any PID file is stale.
        let _ = fs::remove_file(&paths.pid);
        return Ok(false);
    }
    let Some(pid) = read_pid(&paths.pid) else {
        bail!("an OSD preview is running, but its PID file is missing");
    };
    terminate(pid)?;
    if wait_for_lock(&lock).await? {
        let _ = fs::remove_file(&paths.pid);
        return Ok(true);
    }
    bail!("the OSD preview did not exit after SIGTERM")
}

/// The daemon's state when it is busy dictating, read from `state_file`.
/// `None` when idle, stopped, or unknown.
pub fn busy_state(state_file: Option<&Path>) -> Option<String> {
    if !crate::daemon_status::is_daemon_running() {
        return None;
    }
    busy_state_in(state_file?)
}

fn busy_state_in(state_file: &Path) -> Option<String> {
    let state = fs::read_to_string(state_file).ok()?;
    let state = state.trim().to_ascii_lowercase();
    BUSY_STATES.contains(&state.as_str()).then_some(state)
}

async fn wait_for_lock(lock: &File) -> anyhow::Result<bool> {
    let deadline = Instant::now() + RELEASE_TIMEOUT;
    while Instant::now() < deadline {
        if try_lock(lock)? {
            return Ok(true);
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
    Ok(false)
}

fn try_lock(file: &File) -> anyhow::Result<bool> {
    // SAFETY: flock acts only on the valid fd owned by `file`.
    let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if result == 0 {
        return Ok(true);
    }
    let error = std::io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::EWOULDBLOCK) {
        Ok(false)
    } else {
        Err(error.into())
    }
}

fn read_pid(path: &Path) -> Option<i32> {
    let pid: i32 = fs::read_to_string(path).ok()?.trim().parse().ok()?;
    (pid > 1).then_some(pid)
}

fn write_pid(path: &Path, pid: i32) -> anyhow::Result<()> {
    let mut file = File::create(path)?;
    writeln!(file, "{pid}")?;
    file.sync_all()?;
    Ok(())
}

fn terminate(pid: i32) -> anyhow::Result<()> {
    // SAFETY: `pid` is > 1 (see `read_pid`). SIGTERM lets the owner stop
    // its frontend and release the lock.
    if unsafe { libc::kill(pid, libc::SIGTERM) } == 0 {
        return Ok(());
    }
    let error = std::io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) {
        Ok(())
    } else {
        Err(error).context("failed to stop the running OSD preview")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_and_pid_are_separate_files() {
        let paths = PreviewPaths::under(Path::new("/run/user/1000/voxtype"));
        assert_eq!(paths.lock.file_name().unwrap(), "osd-preview.lock");
        assert_eq!(paths.pid.file_name().unwrap(), "osd-preview.pid");
    }

    #[tokio::test]
    async fn stop_without_a_preview_reports_none() {
        let dir = tempfile::tempdir().unwrap();
        let paths = PreviewPaths::under(dir.path());
        assert!(!stop(&paths).await.unwrap());
    }

    #[tokio::test]
    async fn stop_removes_a_stale_pid_without_signalling_it() {
        let dir = tempfile::tempdir().unwrap();
        let paths = PreviewPaths::under(dir.path());
        // Our own PID: signalling it would kill the test.
        fs::write(&paths.pid, format!("{}\n", std::process::id())).unwrap();
        assert!(!stop(&paths).await.unwrap());
        assert!(!paths.pid.exists());
    }

    #[tokio::test]
    async fn lease_publishes_and_removes_its_pid() {
        let dir = tempfile::tempdir().unwrap();
        let paths = PreviewPaths::under(dir.path());
        let lease = PreviewLease::acquire(&paths).await.unwrap();
        assert_eq!(read_pid(&paths.pid), Some(std::process::id() as i32));
        drop(lease);
        assert!(!paths.pid.exists());
        // Released: a second lease takes it straight away.
        let _again = PreviewLease::acquire(&paths).await.unwrap();
    }

    #[test]
    fn invalid_pids_are_never_signalled() {
        let dir = tempfile::tempdir().unwrap();
        let pid = dir.path().join("preview.pid");
        for invalid in ["", "0", "1", "-1", "words"] {
            fs::write(&pid, invalid).unwrap();
            assert_eq!(read_pid(&pid), None);
        }
    }

    #[test]
    fn busy_states_block_and_idle_states_do_not() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        for busy in ["recording", "streaming", "transcribing\n", "Recording"] {
            fs::write(&state, busy).unwrap();
            assert!(busy_state_in(&state).is_some(), "{busy}");
        }
        for idle in ["idle", "stopped", "", "outputting"] {
            fs::write(&state, idle).unwrap();
            assert_eq!(busy_state_in(&state), None, "{idle}");
        }
        assert_eq!(busy_state_in(&dir.path().join("missing")), None);
    }
}
