//! Zero-daemon one-shot dictation locking, turn ordering, and VAD helpers.
//!
//! Uses two `flock(2)` lockfiles inside `Config::runtime_dir()`:
//! - `dictate.lock`: held exclusively while actively recording from the mic.
//!   Releasing it as soon as capture stops (after acquiring `dictate.turn`)
//!   lets a new recording start immediately while the previous one transcribes.
//! - `dictate.turn`: held exclusively from mic-stop through text delivery so
//!   overlapping dictations always deliver text in the order they were spoken.
//!
//! Crash safety: the kernel automatically releases `flock(2)` locks if a
//! recorder crashes or is `SIGKILL`'d, so stale lockfiles can never wedge
//! subsequent `dictate status` or `dictate start` calls.
//!
//! Stale-PID race avoidance: as soon as a starter acquires `dictate.lock`, it
//! truncates the file to 0 bytes before spawning the worker and writes a
//! newline-terminated PID (`"<pid>\n"`) only after the worker PID is known.
//! Readers (`stop` / `cancel` / `toggle`) require a complete newline-terminated
//! PID and retry briefly while the file is empty, so they never read a leftover
//! PID from a previous recording.

use crate::config::{Config, VadBackend};
use crate::error::VadError;
use crate::vad::{self, EnergyVad, VadInit};
use std::fs::{File, OpenOptions};
use std::io;
use std::mem::ManuallyDrop;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::os::unix::io::{AsRawFd, FromRawFd, RawFd};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const DICTATE_LOCK_FILENAME: &str = "dictate.lock";
pub const DICTATE_TURN_FILENAME: &str = "dictate.turn";

/// Current state of zero-daemon dictation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DictateState {
    Idle,
    Recording,
}

impl DictateState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Recording => "recording",
        }
    }
}

/// Path to the recording lockfile inside `runtime_dir`.
pub fn lock_path(runtime_dir: &Path) -> PathBuf {
    runtime_dir.join(DICTATE_LOCK_FILENAME)
}

/// Path to the delivery turn-ordering lockfile inside `runtime_dir`.
pub fn turn_path(runtime_dir: &Path) -> PathBuf {
    runtime_dir.join(DICTATE_TURN_FILENAME)
}

fn open_lock_file(path: &Path) -> io::Result<File> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_CLOEXEC)
        .open(path)
}

fn flock_raw(fd: RawFd, operation: libc::c_int) -> io::Result<bool> {
    loop {
        // SAFETY: `fd` is a valid open file descriptor and `flock` takes only
        // integer arguments.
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

fn try_lock_exclusive(fd: RawFd) -> io::Result<bool> {
    flock_raw(fd, libc::LOCK_EX | libc::LOCK_NB)
}

fn try_lock_shared(fd: RawFd) -> io::Result<bool> {
    flock_raw(fd, libc::LOCK_SH | libc::LOCK_NB)
}

fn lock_exclusive(fd: RawFd) -> io::Result<()> {
    let _ = flock_raw(fd, libc::LOCK_EX)?;
    Ok(())
}

fn unlock(fd: RawFd) {
    // SAFETY: best-effort unlock on a valid open file descriptor.
    let _ = unsafe { libc::flock(fd, libc::LOCK_UN) };
}

fn read_pid_from_file(file: &File) -> io::Result<Option<i32>> {
    let mut buf = [0u8; 64];
    let n = file.read_at(&mut buf, 0)?;
    if n == 0 {
        return Ok(None);
    }
    let text = match std::str::from_utf8(&buf[..n]) {
        Ok(s) => s,
        Err(_) => return Ok(None),
    };
    // Require the terminating newline written by `write_pid` so a reader never
    // observes a truncated half-written PID.
    let Some(line) = text.split_once('\n').map(|(line, _)| line.trim()) else {
        return Ok(None);
    };
    let Ok(pid) = line.parse::<i32>() else {
        return Ok(None);
    };
    // Reject non-positive PIDs and PID 1 to avoid mass-signaling via kill(2).
    Ok((pid > 1).then_some(pid))
}

/// Exclusive `flock(2)` guard for an active `voxtype dictate` recording.
pub struct DictateLock {
    file: File,
}

impl DictateLock {
    /// Try to acquire the exclusive recording lock.
    ///
    /// Returns `Ok(Some(lock))` if acquired (with any leftover PID immediately
    /// cleared to 0 bytes so no concurrent stopper can read a stale PID), or
    /// `Ok(None)` if another recorder is actively holding the lock.
    pub fn try_acquire(runtime_dir: &Path) -> io::Result<Option<Self>> {
        let file = open_lock_file(&lock_path(runtime_dir))?;
        let deadline = Instant::now() + Duration::from_millis(25);
        loop {
            if try_lock_exclusive(file.as_raw_fd())? {
                let lock = Self { file };
                lock.clear_pid();
                return Ok(Some(lock));
            }
            // If another process holds the lock AND has already published a
            // valid PID, it is a real active recording — don't spin.
            if read_pid_from_file(&file)?.is_some() || Instant::now() >= deadline {
                return Ok(None);
            }
            // Brief retry handles a microsecond-wide LOCK_SH from `status` or
            // an exiting recorder releasing its lock.
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Wrap an already-locked file descriptor inherited across `exec`.
    ///
    /// Re-enables `FD_CLOEXEC` immediately so downstream output tools (`wtype`,
    /// `wl-copy`, `--exec CMD`) never inherit the recording lock.
    ///
    /// # Safety
    /// `fd` must be a valid, open file descriptor owned exclusively by the
    /// caller and already locked with `LOCK_EX`.
    pub unsafe fn from_inherited_fd(fd: RawFd) -> io::Result<Self> {
        // SAFETY: `fd` is guaranteed valid by caller contract.
        if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: caller transferred ownership of `fd`.
        let file = unsafe { File::from_raw_fd(fd) };
        Ok(Self { file })
    }

    /// Record the worker's PID in the locked file with a terminating newline.
    pub fn write_pid(&self, pid: u32) -> io::Result<()> {
        let payload = format!("{pid}\n");
        self.file.write_all_at(payload.as_bytes(), 0)?;
        self.file.set_len(payload.len() as u64)?;
        Ok(())
    }

    /// Truncate the lockfile so no stale PID remains on disk.
    pub fn clear_pid(&self) {
        let _ = self.file.set_len(0);
    }

    /// Raw file descriptor (used when passing the lock to a spawned worker).
    pub fn as_raw_fd(&self) -> RawFd {
        self.file.as_raw_fd()
    }

    /// Close this process's handle after handing the lock off to a spawned
    /// child worker, **without** clearing the PID just written for the child.
    pub fn hand_off_to_child(self) {
        let mut this = ManuallyDrop::new(self);
        // SAFETY: `this.file` is dropped exactly once here; `ManuallyDrop`
        // prevents `DictateLock::drop` from clearing the child's PID.
        unsafe { std::ptr::drop_in_place(&mut this.file) };
    }
}

impl Drop for DictateLock {
    fn drop(&mut self) {
        self.clear_pid();
        unlock(self.file.as_raw_fd());
    }
}

/// Exclusive `flock(2)` guard enforcing spoken-order text delivery across
/// overlapping one-shot dictations.
pub struct TurnLock {
    file: File,
}

impl TurnLock {
    /// Block until it is this dictation's turn to transcribe and deliver text.
    pub fn acquire(runtime_dir: &Path) -> io::Result<Self> {
        let file = open_lock_file(&turn_path(runtime_dir))?;
        lock_exclusive(file.as_raw_fd())?;
        Ok(Self { file })
    }
}

impl Drop for TurnLock {
    fn drop(&mut self) {
        unlock(self.file.as_raw_fd());
    }
}

/// Probe whether a zero-daemon dictation is currently recording.
///
/// Uses a non-blocking shared lock (`LOCK_SH | LOCK_NB`) so concurrent status
/// checks never block each other and never block a real recorder.
pub fn probe_status(runtime_dir: &Path) -> io::Result<DictateState> {
    let path = lock_path(runtime_dir);
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_CLOEXEC)
        .open(&path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(DictateState::Idle),
        Err(e) => return Err(e),
    };
    if try_lock_shared(file.as_raw_fd())? {
        unlock(file.as_raw_fd());
        Ok(DictateState::Idle)
    } else {
        Ok(DictateState::Recording)
    }
}

/// Read the active recorder's PID from a locked `dictate.lock`, waiting briefly
/// if a concurrent `start` just truncated the file and hasn't written the new
/// PID yet.
///
/// Returns `Ok(None)` if the lock is (or becomes) free while waiting.
pub fn read_locked_pid(runtime_dir: &Path, timeout: Duration) -> io::Result<Option<i32>> {
    let path = lock_path(runtime_dir);
    let file = match OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_CLOEXEC)
        .open(&path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };

    let deadline = Instant::now() + timeout;
    loop {
        if try_lock_exclusive(file.as_raw_fd())? {
            unlock(file.as_raw_fd());
            return Ok(None);
        }
        if let Some(pid) = read_pid_from_file(&file)? {
            return Ok(Some(pid));
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "dictate.lock is held, but no worker PID was written in time",
            ));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Send `signal` (`SIGINT` for stop, `SIGTERM` for cancel) to the active
/// zero-daemon recorder and wait until it releases `dictate.lock`.
///
/// Returns `Ok(true)` if an active recorder was signalled and released its
/// lock, or `Ok(false)` if no recording was active.
pub fn signal_and_wait_unlock(
    runtime_dir: &Path,
    signal: libc::c_int,
    pid_timeout: Duration,
    unlock_timeout: Duration,
) -> io::Result<bool> {
    let Some(pid) = read_locked_pid(runtime_dir, pid_timeout)? else {
        return Ok(false);
    };

    // SAFETY: `pid` was validated `> 1` by `read_pid_from_file`.
    let rc = unsafe { libc::kill(pid, signal) };
    if rc != 0 {
        let err = io::Error::last_os_error();
        if err.raw_os_error() != Some(libc::ESRCH) {
            return Err(err);
        }
    }

    wait_for_unlock(runtime_dir, unlock_timeout)?;
    Ok(true)
}

/// Wait until `dictate.lock` is released (meaning capture has stopped and a new
/// recording may begin immediately).
pub fn wait_for_unlock(runtime_dir: &Path, timeout: Duration) -> io::Result<()> {
    let path = lock_path(runtime_dir);
    let file = match OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_CLOEXEC)
        .open(&path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };

    let started = Instant::now();
    let deadline = started + timeout;
    loop {
        if try_lock_exclusive(file.as_raw_fd())? {
            unlock(file.as_raw_fd());
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "timed out waiting for active dictation recorder to release dictate.lock",
            ));
        }
        let sleep = if started.elapsed() < Duration::from_millis(100) {
            Duration::from_millis(2)
        } else {
            Duration::from_millis(10)
        };
        std::thread::sleep(sleep);
    }
}

/// Build the VAD detector used by zero-daemon `voxtype dictate`.
///
/// - When `--no-vad` is passed (`disabled == true`), returns `Ok(None)`.
/// - When `[vad] enabled = true`, uses `vad::create_vad(config)` so Silero /
///   configured backend settings apply.
/// - When `[vad] enabled = false` (the backwards-compatible default), still
///   activates Voxtype's real adaptive `EnergyVad` so silent one-shot
///   recordings never hallucinate text.
pub fn create_dictate_vad(config: &Config, disabled: bool) -> Result<Option<VadInit>, VadError> {
    if disabled {
        return Ok(None);
    }
    if config.vad.enabled {
        return vad::create_vad(config);
    }
    Ok(Some(VadInit {
        detector: Box::new(EnergyVad::new(&config.vad)),
        backend: VadBackend::Energy,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tempfile::TempDir;

    #[test]
    fn status_tracks_lock_lifecycle_and_drops_cleanly() {
        let dir = TempDir::new().unwrap();
        assert_eq!(probe_status(dir.path()).unwrap(), DictateState::Idle);

        let lock = DictateLock::try_acquire(dir.path())
            .unwrap()
            .expect("should acquire idle lock");
        lock.write_pid(std::process::id()).unwrap();
        assert_eq!(probe_status(dir.path()).unwrap(), DictateState::Recording);
        assert!(
            DictateLock::try_acquire(dir.path()).unwrap().is_none(),
            "second concurrent acquire must fail while held"
        );
        assert_eq!(
            read_locked_pid(dir.path(), Duration::from_millis(100)).unwrap(),
            Some(std::process::id() as i32)
        );

        drop(lock);
        assert_eq!(probe_status(dir.path()).unwrap(), DictateState::Idle);
        // Drop must clear the PID file on disk too.
        let leftover = std::fs::read_to_string(lock_path(dir.path())).unwrap();
        assert!(leftover.is_empty());
    }

    #[test]
    fn stale_pid_is_cleared_before_new_pid_is_published() {
        let dir = TempDir::new().unwrap();
        // Simulate a crashed predecessor that left a stale PID on disk.
        std::fs::write(lock_path(dir.path()), "999999\n").unwrap();
        assert_eq!(probe_status(dir.path()).unwrap(), DictateState::Idle);

        // New starter acquires lock -> stale PID is wiped immediately!
        let lock = DictateLock::try_acquire(dir.path())
            .unwrap()
            .expect("unlocked stale file must be acquirable");
        assert!(
            std::fs::read_to_string(lock_path(dir.path()))
                .unwrap()
                .is_empty(),
            "stale PID must be truncated immediately upon acquire"
        );

        // A concurrent reader waits for the real PID rather than seeing 999999.
        let dir_path = dir.path().to_path_buf();
        let reader =
            std::thread::spawn(move || read_locked_pid(&dir_path, Duration::from_secs(1)).unwrap());
        std::thread::sleep(Duration::from_millis(20));
        lock.write_pid(42424).unwrap();

        assert_eq!(reader.join().unwrap(), Some(42424));
    }

    #[test]
    fn hand_off_to_child_preserves_written_pid() {
        let dir = TempDir::new().unwrap();
        let lock = DictateLock::try_acquire(dir.path()).unwrap().unwrap();
        lock.write_pid(54321).unwrap();
        lock.hand_off_to_child();

        // PID stays in file because Drop's clear_pid was skipped on handoff.
        assert_eq!(
            std::fs::read_to_string(lock_path(dir.path())).unwrap(),
            "54321\n"
        );
    }

    #[test]
    fn turn_lock_orders_overlapping_deliveries_strictly() {
        let dir = TempDir::new().unwrap();
        let order = Arc::new(Mutex::new(Vec::<&'static str>::new()));

        let turn1 = TurnLock::acquire(dir.path()).unwrap();
        let dir_path = dir.path().to_path_buf();
        let order_clone = Arc::clone(&order);
        let worker2 = std::thread::spawn(move || {
            let _turn2 = TurnLock::acquire(&dir_path).unwrap();
            order_clone.lock().unwrap().push("second");
        });

        // Give worker2 time to block on dictate.turn while worker1 finishes.
        std::thread::sleep(Duration::from_millis(30));
        order.lock().unwrap().push("first");
        drop(turn1);

        worker2.join().unwrap();
        assert_eq!(*order.lock().unwrap(), vec!["first", "second"]);
    }

    #[test]
    fn default_dictate_vad_filters_silence_and_accepts_speech() {
        let config = Config::default();
        assert!(!config.vad.enabled);

        let vad = create_dictate_vad(&config, false)
            .unwrap()
            .expect("dictate should enable adaptive EnergyVad by default");

        // 1 second of silence -> no speech
        let silence = vec![0.0_f32; 16_000];
        assert!(!vad.detector.detect(&silence).unwrap().has_speech);

        // 1 second of steady quiet background hum -> no speech
        let hum: Vec<f32> = (0..16_000)
            .map(|i| 0.002 * (2.0 * std::f32::consts::PI * 60.0 * i as f32 / 16_000.0).sin())
            .collect();
        assert!(!vad.detector.detect(&hum).unwrap().has_speech);

        // 0.2s silence + 0.5s clear tone + 0.3s silence -> speech detected
        let mut speech = vec![0.0_f32; 16_000];
        for (i, sample) in speech[3_200..11_200].iter_mut().enumerate() {
            *sample = 0.15 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 16_000.0).sin();
        }
        assert!(vad.detector.detect(&speech).unwrap().has_speech);

        // --no-vad disables it cleanly
        assert!(create_dictate_vad(&config, true).unwrap().is_none());
    }
}
