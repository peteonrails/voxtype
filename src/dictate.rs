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
use crate::vad::{self, VadInit, VadResult, VoiceActivityDetector};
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

/// Sample rate expected by [`DictateSpeechGate`] and [`ChunkSpeechGate`].
const DICTATE_SAMPLE_RATE: usize = 16_000;
/// 30 ms analysis frame (480 samples at 16 kHz), matching `omarchy-dictation`.
const DICTATE_FRAME_MS: usize = 30;
const DICTATE_FRAME_SAMPLES: usize = DICTATE_SAMPLE_RATE * DICTATE_FRAME_MS / 1000;
/// Adaptive quiet-mic speech gate bounds (ported from `omarchy-dictation`):
/// `least = min(-50 dB, max(-68 dB, 3 * p10_bg))`.
const QUIET_MIC_CEILING: f32 = 0.003; // ~-50 dBFS
const QUIET_MIC_FLOOR: f32 = 0.0004; // ~-68 dBFS
const QUIET_MIC_BG_MULTIPLE: f32 = 3.0;
const QUIET_MIC_MIN_SPEECH_FRAMES: usize = 6; // 180 ms
const QUIET_MIC_MIN_RUN_FRAMES: usize = 3; // 90 ms (rejects isolated clicks)
const TRAILING_TAIL_MAX_SAMPLES: usize = 5 * DICTATE_SAMPLE_RATE;

fn frame_rms_30ms(samples: &[f32]) -> Vec<f32> {
    samples
        .as_chunks::<DICTATE_FRAME_SAMPLES>()
        .0
        .iter()
        .map(|chunk| {
            let sum: f32 = chunk.iter().map(|&s| s * s).sum();
            (sum / DICTATE_FRAME_SAMPLES as f32).sqrt()
        })
        .collect()
}

fn adaptive_quiet_threshold(frame_rms: &[f32]) -> f32 {
    if frame_rms.is_empty() {
        return QUIET_MIC_FLOOR;
    }
    let mut sorted = frame_rms.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let p10 = sorted[sorted.len() / 10];
    (QUIET_MIC_BG_MULTIPLE * p10).clamp(QUIET_MIC_FLOOR, QUIET_MIC_CEILING)
}

/// Stateful per-chunk speech gate for pause-segmented dictations, porting
/// `omarchy-dictation`'s `has_speech` + `Loud` trailing-tail guard
/// (`no-made-up-endings`).
///
/// Tracks the 90th-percentile loudness of prior spoken chunks so a short
/// (`<= 5s`) trailing chunk after a pause only passes if its peak exceeds
/// `loud / 4`.
#[derive(Debug, Default, Clone)]
pub struct ChunkSpeechGate {
    loud: f32,
}

impl ChunkSpeechGate {
    pub fn new() -> Self {
        Self { loud: 0.0 }
    }

    pub fn reset(&mut self) {
        self.loud = 0.0;
    }

    /// Return `true` when `samples` contains real speech rather than silence,
    /// clicks, or a quiet trailing tail left over after a pause.
    pub fn has_speech(&mut self, samples: &[f32], is_last: bool) -> bool {
        let frame_rms = frame_rms_30ms(samples);
        if frame_rms.is_empty() {
            return false;
        }
        let mut sorted = frame_rms.clone();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let p10 = sorted[sorted.len() / 10];
        let least = (QUIET_MIC_BG_MULTIPLE * p10).clamp(QUIET_MIC_FLOOR, QUIET_MIC_CEILING);

        let mut spoken = 0usize;
        let mut longest_run = 0usize;
        let mut run = 0usize;
        for &rms in &frame_rms {
            if rms > least {
                spoken += 1;
                run += 1;
                longest_run = longest_run.max(run);
            } else {
                run = 0;
            }
        }

        let peak = *sorted.last().unwrap_or(&0.0);
        let speech = spoken >= QUIET_MIC_MIN_SPEECH_FRAMES
            && longest_run >= QUIET_MIC_MIN_RUN_FRAMES
            && (!is_last || samples.len() > TRAILING_TAIL_MAX_SAMPLES || peak > self.loud / 4.0);
        if speech {
            self.loud = sorted[sorted.len() * 9 / 10];
        }
        speech
    }
}

/// Zero-daemon adaptive speech gate for `voxtype dictate` / `--oneshot`.
///
/// Combines two portable optimizations from `omarchy-dictation`:
/// 1. **Quiet-mic 10th-percentile adaptive floor**: accepts speech down to
///    `-68 dBFS` when it rises `3×` above the recording's 10th-percentile
///    background noise (capped at `-50 dBFS`), while requiring `>= 6` speech
///    frames (180 ms) with at least a 3-frame (90 ms) contiguous run so steady
///    hum and isolated clicks are still rejected.
/// 2. **Trailing-silence tail guard (`no-made-up-endings`)**: reports
///    `last_speech_end_secs` while discarding short (`<= 5s`) post-pause
///    low-energy tails (`peak <= loud / 4` of the preceding 90th-percentile
///    loudness), so `vad::trim_trailing_silence` trims them before inference.
#[derive(Debug, Default, Clone)]
pub struct DictateSpeechGate;

impl VoiceActivityDetector for DictateSpeechGate {
    fn detect(&self, samples: &[f32]) -> Result<VadResult, VadError> {
        let frame_rms = frame_rms_30ms(samples);
        if frame_rms.is_empty() {
            return Ok(VadResult {
                has_speech: false,
                speech_duration_secs: 0.0,
                speech_ratio: 0.0,
                rms_energy: 0.0,
                last_speech_end_secs: None,
            });
        }

        let total_frames = frame_rms.len();
        let threshold = adaptive_quiet_threshold(&frame_rms);

        let mut speech_frames = 0usize;
        let mut runs: Vec<(usize, usize)> = Vec::new();
        let mut run = 0usize;
        for (idx, &rms) in frame_rms.iter().enumerate() {
            if rms > threshold {
                run += 1;
            } else {
                if run >= QUIET_MIC_MIN_RUN_FRAMES {
                    speech_frames += run;
                    runs.push((idx - run, idx));
                }
                run = 0;
            }
        }
        if run >= QUIET_MIC_MIN_RUN_FRAMES {
            speech_frames += run;
            runs.push((total_frames - run, total_frames));
        }

        let avg_rms = frame_rms.iter().sum::<f32>() / total_frames as f32;
        let speech_duration_secs = (speech_frames * DICTATE_FRAME_MS) as f32 / 1000.0;
        let speech_ratio = speech_frames as f32 / total_frames as f32;
        let has_speech = speech_frames >= QUIET_MIC_MIN_SPEECH_FRAMES;
        let last_speech_end_secs = if has_speech {
            vad::last_speech_end_with_tail_guard(&frame_rms, &runs, DICTATE_FRAME_MS)
        } else {
            None
        };

        tracing::debug!(
            "DictateSpeechGate result: has_speech={}, speech_duration={:.2}s ({} frames), \
             avg_rms={:.5}, threshold={:.5}, last_speech_end={:?}",
            has_speech,
            speech_duration_secs,
            speech_frames,
            avg_rms,
            threshold,
            last_speech_end_secs
        );

        Ok(VadResult {
            has_speech,
            speech_duration_secs,
            speech_ratio,
            rms_energy: avg_rms,
            last_speech_end_secs,
        })
    }
}

/// Build the VAD detector used by zero-daemon `voxtype dictate`.
///
/// - When `--no-vad` is passed (`disabled == true`), returns `Ok(None)`.
/// - When `[vad] enabled = true`, uses `vad::create_vad(config)` so Silero /
///   configured backend settings apply.
/// - When `[vad] enabled = false` (the backwards-compatible default), activates
///   [`DictateSpeechGate`] so quiet microphones work down to `-68 dBFS` while
///   silence, clicks, and low-energy post-pause tails never hallucinate text.
pub fn create_dictate_vad(config: &Config, disabled: bool) -> Result<Option<VadInit>, VadError> {
    if disabled {
        return Ok(None);
    }
    if config.vad.enabled {
        return vad::create_vad(config);
    }
    Ok(Some(VadInit {
        detector: Box::new(DictateSpeechGate),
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

    #[test]
    fn quiet_mic_speech_down_to_minus_60_db_is_accepted_while_clicks_are_rejected() {
        let gate = DictateSpeechGate;

        // Ultra-quiet mic: -75 dBFS background (~0.00018 amp) with 0.5s speech
        // at -60 dBFS (~0.0014 amp, RMS ~0.001 > 0.0004 floor & > 3x p10).
        let mut quiet_mic = vec![0.00015_f32; 2 * DICTATE_SAMPLE_RATE];
        for (i, s) in quiet_mic[8_000..16_000].iter_mut().enumerate() {
            *s += 0.0014 * (2.0 * std::f32::consts::PI * 300.0 * i as f32 / 16_000.0).sin();
        }
        let res = gate.detect(&quiet_mic).unwrap();
        assert!(res.has_speech, "quiet-mic speech should pass: {res:?}");

        // Isolated 1-frame (30ms) clicks spaced out must still be rejected.
        let mut clicks = vec![0.0_f32; 3 * DICTATE_SAMPLE_RATE];
        for k in 0..8 {
            let start = k * 4_800;
            for (i, s) in clicks[start..start + DICTATE_FRAME_SAMPLES]
                .iter_mut()
                .enumerate()
            {
                *s = 0.25 * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 16_000.0).sin();
            }
        }
        assert!(
            !gate.detect(&clicks).unwrap().has_speech,
            "isolated clicks must not count as speech"
        );
    }

    #[test]
    fn dictate_gate_trims_short_quiet_trailing_tail_and_chunk_gate_matches_loud_ratio() {
        let gate = DictateSpeechGate;

        // 2.0s loud speech (amp 0.30) + 1.0s silence + 1.0s quiet tail (amp 0.01)
        let mut samples = vec![0.0_f32; 4 * DICTATE_SAMPLE_RATE];
        for (i, s) in samples[0..2 * DICTATE_SAMPLE_RATE].iter_mut().enumerate() {
            *s = 0.30 * (2.0 * std::f32::consts::PI * 300.0 * i as f32 / 16_000.0).sin();
        }
        for (i, s) in samples[3 * DICTATE_SAMPLE_RATE..].iter_mut().enumerate() {
            *s = 0.01 * (2.0 * std::f32::consts::PI * 300.0 * i as f32 / 16_000.0).sin();
        }
        let res = gate.detect(&samples).unwrap();
        assert!(res.has_speech);
        let end = res.last_speech_end_secs.expect("must set speech end");
        assert!(
            (end - 2.0).abs() < 0.1,
            "short quiet tail after pause must trim back to ~2.0s, got {end:.2}s"
        );

        // Stateful ChunkSpeechGate mirrors dictate.c's Loud guard directly:
        let mut chunks = ChunkSpeechGate::new();
        let loud_chunk: Vec<f32> = (0..2 * DICTATE_SAMPLE_RATE)
            .map(|i| 0.30 * (2.0 * std::f32::consts::PI * 300.0 * i as f32 / 16_000.0).sin())
            .collect();
        let quiet_short_tail: Vec<f32> = (0..2 * DICTATE_SAMPLE_RATE)
            .map(|i| 0.01 * (2.0 * std::f32::consts::PI * 300.0 * i as f32 / 16_000.0).sin())
            .collect();
        let quiet_long_tail: Vec<f32> = (0..6 * DICTATE_SAMPLE_RATE)
            .map(|i| 0.01 * (2.0 * std::f32::consts::PI * 300.0 * i as f32 / 16_000.0).sin())
            .collect();
        let loud_short_tail: Vec<f32> = (0..2 * DICTATE_SAMPLE_RATE)
            .map(|i| 0.15 * (2.0 * std::f32::consts::PI * 300.0 * i as f32 / 16_000.0).sin())
            .collect();

        assert!(chunks.has_speech(&loud_chunk, false));
        assert!(
            !chunks.has_speech(&quiet_short_tail, true),
            "short final tail <= loud/4 must be rejected"
        );
        assert!(
            chunks.has_speech(&quiet_long_tail, true),
            "final chunk > 5s must be accepted even when quiet"
        );
        assert!(
            chunks.has_speech(&loud_short_tail, true),
            "short final chunk > loud/4 must be accepted"
        );
    }
}
