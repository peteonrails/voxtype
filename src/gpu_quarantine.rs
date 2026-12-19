//! Keeping voxtype off a GPU whose driver crashed it.
//!
//! A segfault or abort inside a GPU driver takes the whole daemon down, and
//! nothing in-process can catch it. systemd restarts the daemon, which would
//! load the model onto the same GPU and crash again. So around each GPU
//! phase (loading a model, transcribing, freeing it) the daemon leaves a
//! breadcrumb in `$XDG_RUNTIME_DIR/voxtype/gpu-inflight` naming the device,
//! the driver, the phase and its own PID, and removes it when the phase ends.
//!
//! A daemon that starts and finds a breadcrumb from a process that is no
//! longer running knows its predecessor died on the GPU, and records a
//! strike in `~/.local/state/voxtype/gpu-quarantine.json`:
//!
//! - one strike: transcribe on the CPU for [`SHORT_QUARANTINE_SECS`];
//! - two strikes within [`STRIKE_WINDOW_SECS`] on the same driver: stay on
//!   the CPU until the driver changes or `voxtype setup gpu --retry`.
//!
//! A GPU engine that runs in a helper process (the GGUF worker) cannot take
//! the daemon down; its crash is recorded as a strike directly.

use crate::config::Config;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

/// The breadcrumb file in the runtime directory.
pub const INFLIGHT_FILE: &str = "gpu-inflight";
/// The strike record in the state directory.
pub const STATE_FILE: &str = "gpu-quarantine.json";
/// How long one crash keeps the GPU off.
pub const SHORT_QUARANTINE_SECS: u64 = 10 * 60;
/// Two crashes this close together keep the GPU off until the driver changes.
pub const STRIKE_WINDOW_SECS: u64 = 24 * 60 * 60;
/// Strikes older than this are forgotten.
const STRIKE_MEMORY_SECS: u64 = 30 * 24 * 60 * 60;
/// At most this many strikes are kept.
const MAX_STRIKES: usize = 20;

/// Only the daemon writes breadcrumbs: a CLI command running on the GPU at
/// the same time must not overwrite or remove the daemon's.
static BREADCRUMBS: AtomicBool = AtomicBool::new(false);

/// GPU phases in progress in this process, newest last; the file shows the
/// newest.
static ACTIVE: Mutex<Vec<(u64, Breadcrumb)>> = Mutex::new(Vec::new());
static NEXT_PHASE_ID: AtomicU64 = AtomicU64::new(0);

/// What was running on the GPU, as written before a GPU phase starts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Breadcrumb {
    pub pid: u32,
    /// The process's start time in clock ticks since boot, so a PID reused
    /// by an unrelated process is not mistaken for the one that wrote this.
    #[serde(default)]
    pub process_start: Option<u64>,
    /// The device, such as "vulkan:0" or "vulkan:auto"
    pub device: String,
    /// The driver version, when it can be read
    #[serde(default)]
    pub driver: Option<String>,
    /// Changes whenever the GPU driver is updated
    #[serde(default)]
    pub driver_fingerprint: String,
    /// "load", "transcribe", "unload" and so on
    pub phase: String,
    /// What was using the GPU, such as "whisper"
    #[serde(default)]
    pub engine: String,
    /// Unix seconds when the phase began
    pub started_at: u64,
}

/// One crash on the GPU.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Strike {
    /// Unix seconds when the crash was noticed
    pub at: u64,
    pub device: String,
    #[serde(default)]
    pub driver: Option<String>,
    #[serde(default)]
    pub driver_fingerprint: String,
    pub phase: String,
    #[serde(default)]
    pub engine: String,
    /// What happened, for the user
    pub cause: String,
}

/// The strike record.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuarantineState {
    #[serde(default)]
    pub strikes: Vec<Strike>,
    /// Strikes up to this time no longer count (`setup gpu --retry`).
    #[serde(default)]
    pub cleared_at: Option<u64>,
}

/// Whether GPU work may run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Gpu,
    Cpu(Quarantine),
}

/// Why the GPU is off, and for how long.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quarantine {
    /// Unix seconds when the GPU may be used again; `None` until the driver
    /// changes or the user retries.
    pub until: Option<u64>,
    /// The crash that put it there
    pub strike: Strike,
}

impl Verdict {
    pub fn allows_gpu(&self) -> bool {
        matches!(self, Verdict::Gpu)
    }
}

impl Quarantine {
    /// One line for logs, `voxtype status` and `setup gpu --status`.
    pub fn summary(&self, now: u64) -> String {
        let cause = format!("{} on {}", self.strike.cause, self.strike.device);
        match self.until {
            Some(until) => format!(
                "GPU paused after a crash ({}): using the CPU for {} more minute(s)",
                cause,
                until.saturating_sub(now).div_ceil(60).max(1)
            ),
            None => format!(
                "GPU off after repeated crashes ({}): using the CPU until the graphics \
                 driver changes. Run: voxtype setup gpu --retry",
                cause
            ),
        }
    }
}

impl QuarantineState {
    fn live_strikes(&self) -> impl Iterator<Item = &Strike> {
        let cleared = self.cleared_at.unwrap_or(0);
        self.strikes.iter().filter(move |s| s.at > cleared)
    }

    /// What the strike record says for a driver with `fingerprint` at `now`.
    pub fn verdict(&self, now: u64, fingerprint: &str) -> Verdict {
        let strikes: Vec<&Strike> = self.live_strikes().collect();

        // Two crashes within a day on one driver: off until that changes.
        let repeated = strikes.windows(2).rev().find(|pair| {
            pair[1].at.saturating_sub(pair[0].at) <= STRIKE_WINDOW_SECS
                && pair[0].driver_fingerprint == pair[1].driver_fingerprint
        });
        if let Some(pair) = repeated {
            if pair[1].driver_fingerprint == fingerprint {
                return Verdict::Cpu(Quarantine {
                    until: None,
                    strike: strikes.last().copied().unwrap_or(pair[1]).clone(),
                });
            }
        }

        match strikes.last() {
            Some(last) if now < last.at + SHORT_QUARANTINE_SECS => Verdict::Cpu(Quarantine {
                until: Some(last.at + SHORT_QUARANTINE_SECS),
                strike: (*last).clone(),
            }),
            _ => Verdict::Gpu,
        }
    }

    fn record(&mut self, strike: Strike) {
        let now = strike.at;
        self.strikes
            .retain(|s| now.saturating_sub(s.at) <= STRIKE_MEMORY_SECS);
        self.strikes.push(strike);
        let excess = self.strikes.len().saturating_sub(MAX_STRIKES);
        self.strikes.drain(..excess);
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn inflight_path() -> PathBuf {
    Config::runtime_dir().join(INFLIGHT_FILE)
}

pub fn state_path() -> PathBuf {
    Config::state_dir().join(STATE_FILE)
}

/// Let this process write breadcrumbs. The daemon calls it once at startup,
/// after [`check_previous_run`].
pub fn enable_breadcrumbs() {
    BREADCRUMBS.store(true, Ordering::SeqCst);
}

/// Marks a GPU phase in progress; ending it (dropping it) removes the mark.
#[must_use = "the phase ends when this is dropped"]
pub struct Phase {
    id: Option<u64>,
}

/// Note that GPU work of `phase` starts on `device` for `engine`.
pub fn phase(engine: &str, device: &str, phase: &str) -> Phase {
    if !BREADCRUMBS.load(Ordering::SeqCst) {
        return Phase { id: None };
    }
    let driver = driver_info();
    let crumb = Breadcrumb {
        pid: std::process::id(),
        process_start: process_start(std::process::id()),
        device: device.to_string(),
        driver: driver.version,
        driver_fingerprint: driver.fingerprint,
        phase: phase.to_string(),
        engine: engine.to_string(),
        started_at: now_secs(),
    };
    let id = NEXT_PHASE_ID.fetch_add(1, Ordering::Relaxed);
    let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
    write_breadcrumb(&inflight_path(), &crumb);
    active.push((id, crumb));
    Phase { id: Some(id) }
}

impl Drop for Phase {
    fn drop(&mut self) {
        let Some(id) = self.id else { return };
        let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        active.retain(|(i, _)| *i != id);
        match active.last() {
            Some((_, newest)) => write_breadcrumb(&inflight_path(), newest),
            None => {
                let _ = std::fs::remove_file(inflight_path());
            }
        }
    }
}

/// The daemon is exiting normally: whatever GPU work another thread is
/// still doing, this process did not crash on it.
pub fn clean_exit() {
    if !BREADCRUMBS.swap(false, Ordering::SeqCst) {
        return;
    }
    ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).clear();
    remove_if_ours(&inflight_path());
}

fn remove_if_ours(path: &Path) {
    if read_breadcrumb(path).is_some_and(|c| c.pid == std::process::id()) {
        let _ = std::fs::remove_file(path);
    }
}

fn write_breadcrumb(path: &Path, crumb: &Breadcrumb) {
    let Ok(json) = serde_json::to_vec(crumb) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    if std::fs::write(&tmp, json).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

fn read_breadcrumb(path: &Path) -> Option<Breadcrumb> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Check for a breadcrumb a crashed predecessor left behind, and record it
/// as a strike. Returns the strike, for the daemon to tell the user.
pub fn check_previous_run() -> Option<Strike> {
    check_previous_run_in(&inflight_path(), &state_path(), now_secs())
}

fn check_previous_run_in(inflight: &Path, state: &Path, now: u64) -> Option<Strike> {
    if !inflight.exists() {
        return None;
    }
    let Some(crumb) = read_breadcrumb(inflight) else {
        tracing::debug!("Removing an unreadable {}", inflight.display());
        let _ = std::fs::remove_file(inflight);
        return None;
    };
    if crumb.pid == std::process::id() || process_alive(crumb.pid, crumb.process_start) {
        return None;
    }
    let _ = std::fs::remove_file(inflight);
    let strike = Strike {
        at: now,
        device: crumb.device,
        driver: crumb.driver,
        driver_fingerprint: crumb.driver_fingerprint,
        cause: format!("voxtype stopped during GPU {}", crumb.phase),
        phase: crumb.phase,
        engine: crumb.engine,
    };
    record_in(state, strike.clone());
    tracing::warn!(
        device = %strike.device,
        driver = ?strike.driver,
        phase = %strike.phase,
        "The previous voxtype process died during GPU work; recorded a GPU strike"
    );
    Some(strike)
}

/// Record a crash on the GPU noticed while running, such as a GPU helper
/// process killed by a signal.
pub fn record_crash(engine: &str, device: &str, phase: &str, cause: &str) -> Verdict {
    let driver = driver_info();
    let strike = Strike {
        at: now_secs(),
        device: device.to_string(),
        driver: driver.version,
        driver_fingerprint: driver.fingerprint.clone(),
        phase: phase.to_string(),
        engine: engine.to_string(),
        cause: cause.to_string(),
    };
    tracing::warn!(device, phase, cause, "Recorded a GPU strike");
    let state = record_in(&state_path(), strike);
    state.verdict(now_secs(), &driver.fingerprint)
}

fn record_in(path: &Path, strike: Strike) -> QuarantineState {
    let mut state = load_from(path);
    state.record(strike);
    if let Err(e) = save_to(path, &state) {
        tracing::warn!("Cannot save {}: {}", path.display(), e);
    }
    state
}

pub fn load() -> QuarantineState {
    load_from(&state_path())
}

fn load_from(path: &Path) -> QuarantineState {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn save_to(path: &Path, state: &QuarantineState) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(state)?)?;
    std::fs::rename(&tmp, path)
}

/// Whether GPU work may run now, from the strike record and this driver.
pub fn verdict() -> Verdict {
    load().verdict(now_secs(), &driver_info().fingerprint)
}

/// [`verdict`] as a reason to stay on the CPU, logged once per call site.
pub fn cpu_reason() -> Option<String> {
    match verdict() {
        Verdict::Gpu => None,
        Verdict::Cpu(q) => Some(q.summary(now_secs())),
    }
}

/// `voxtype setup gpu --retry`: forget the strikes so far. Returns whether
/// the GPU had been off.
pub fn retry() -> std::io::Result<bool> {
    let path = state_path();
    let mut state = load_from(&path);
    let was_off = !state
        .verdict(now_secs(), &driver_info().fingerprint)
        .allows_gpu();
    state.cleared_at = Some(now_secs());
    save_to(&path, &state)?;
    Ok(was_off)
}

/// The GPU driver in use, as far as can be read without a GPU API.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DriverInfo {
    /// A version a person would recognise, when there is one
    pub version: Option<String>,
    /// Changes when the kernel, the NVIDIA module or any Vulkan driver
    /// library is updated
    pub fingerprint: String,
}

/// Read the driver identity: the kernel release (in-tree GPU drivers), the
/// NVIDIA module version, and every installed Vulkan driver library's size
/// and modification time, so a Mesa update counts as a driver change.
pub fn driver_info() -> DriverInfo {
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .ok()
        .map(|s| s.trim().to_string());
    let nvidia = std::fs::read_to_string("/sys/module/nvidia/version")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let icds = vulkan_icd_libraries(&[
        Path::new("/usr/share/vulkan/icd.d"),
        Path::new("/etc/vulkan/icd.d"),
        Path::new("/usr/local/share/vulkan/icd.d"),
    ]);
    let version = match (&nvidia, &kernel) {
        (Some(nv), _) => Some(format!("NVIDIA {nv}")),
        (None, Some(k)) => Some(format!("Linux {k}")),
        (None, None) => None,
    };
    let fingerprint = format!(
        "kernel={};nvidia={};icd={}",
        kernel.unwrap_or_default(),
        nvidia.unwrap_or_default(),
        icds.join(",")
    );
    DriverInfo {
        version,
        fingerprint,
    }
}

/// `name:size:mtime` for each Vulkan driver library the ICD manifests name.
fn vulkan_icd_libraries(dirs: &[&Path]) -> Vec<String> {
    let mut out = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let Some(library) = std::fs::read(&path)
                .ok()
                .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
                .and_then(|v| v["ICD"]["library_path"].as_str().map(str::to_string))
            else {
                continue;
            };
            let resolved = resolve_library(&library);
            let stamp = resolved
                .as_deref()
                .and_then(|p| std::fs::metadata(p).ok())
                .map(|m| {
                    let mtime = m
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    format!("{}:{}", m.len(), mtime)
                })
                .unwrap_or_else(|| "missing".to_string());
            out.push(format!("{library}:{stamp}"));
        }
    }
    out.sort();
    out
}

fn resolve_library(library: &str) -> Option<PathBuf> {
    let path = Path::new(library);
    if path.is_absolute() {
        return Some(path.to_path_buf());
    }
    [
        "/usr/lib",
        "/usr/lib64",
        "/usr/lib/x86_64-linux-gnu",
        "/usr/lib/aarch64-linux-gnu",
        "/usr/local/lib",
    ]
    .iter()
    .map(|dir| Path::new(dir).join(path))
    .find(|p| p.exists())
}

/// A process's start time in clock ticks since boot (field 22 of
/// `/proc/<pid>/stat`).
fn process_start(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name is in parentheses and may hold spaces.
    let after_name = &stat[stat.rfind(')')? + 1..];
    after_name.split_whitespace().nth(19)?.parse().ok()
}

/// Whether `pid` is still the process that wrote a breadcrumb.
fn process_alive(pid: u32, start: Option<u64>) -> bool {
    if Path::new("/proc/self/stat").exists() {
        return match (process_start(pid), start) {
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

    fn strike(at: u64, fingerprint: &str) -> Strike {
        Strike {
            at,
            device: "vulkan:0".into(),
            driver: Some("Linux 6.1".into()),
            driver_fingerprint: fingerprint.into(),
            phase: "transcribe".into(),
            engine: "whisper".into(),
            cause: "voxtype stopped during GPU transcribe".into(),
        }
    }

    fn with(strikes: Vec<Strike>) -> QuarantineState {
        QuarantineState {
            strikes,
            cleared_at: None,
        }
    }

    const T: u64 = 1_800_000_000;

    #[test]
    fn no_strikes_means_the_gpu() {
        assert_eq!(QuarantineState::default().verdict(T, "a"), Verdict::Gpu);
    }

    #[test]
    fn one_strike_means_the_cpu_for_ten_minutes() {
        let state = with(vec![strike(T, "a")]);
        match state.verdict(T + 60, "a") {
            Verdict::Cpu(q) => {
                assert_eq!(q.until, Some(T + SHORT_QUARANTINE_SECS));
                assert!(
                    q.summary(T + 60).contains("9 more minute"),
                    "{}",
                    q.summary(T + 60)
                );
            }
            v => panic!("{v:?}"),
        }
        assert_eq!(state.verdict(T + SHORT_QUARANTINE_SECS, "a"), Verdict::Gpu);
    }

    #[test]
    fn two_strikes_in_a_day_mean_the_cpu_until_the_driver_changes() {
        let state = with(vec![strike(T, "a"), strike(T + 3_600, "a")]);
        let week_later = T + 7 * 24 * 3_600;
        match state.verdict(week_later, "a") {
            Verdict::Cpu(q) => {
                assert_eq!(q.until, None);
                assert!(q.summary(week_later).contains("--retry"));
            }
            v => panic!("{v:?}"),
        }
        assert_eq!(state.verdict(week_later, "b"), Verdict::Gpu, "new driver");
    }

    #[test]
    fn strikes_a_day_apart_or_on_different_drivers_are_one_each() {
        let apart = with(vec![
            strike(T, "a"),
            strike(T + STRIKE_WINDOW_SECS + 1, "a"),
        ]);
        let later = T + STRIKE_WINDOW_SECS + 1 + SHORT_QUARANTINE_SECS;
        assert_eq!(apart.verdict(later, "a"), Verdict::Gpu);

        let upgraded = with(vec![strike(T, "a"), strike(T + 60, "b")]);
        assert_eq!(
            upgraded.verdict(T + 60 + SHORT_QUARANTINE_SECS, "b"),
            Verdict::Gpu
        );
    }

    #[test]
    fn retry_forgets_the_strikes_so_far() {
        let mut state = with(vec![strike(T, "a"), strike(T + 60, "a")]);
        state.cleared_at = Some(T + 120);
        assert_eq!(state.verdict(T + 180, "a"), Verdict::Gpu);
        // A new crash after the retry counts from one again.
        state.record(strike(T + 200, "a"));
        assert!(matches!(
            state.verdict(T + 260, "a"),
            Verdict::Cpu(Quarantine { until: Some(_), .. })
        ));
    }

    #[test]
    fn the_record_stays_small() {
        let mut state = QuarantineState::default();
        for i in 0..50 {
            state.record(strike(T + i, "a"));
        }
        assert_eq!(state.strikes.len(), MAX_STRIKES);
        state.record(strike(T + STRIKE_MEMORY_SECS + 100, "a"));
        assert_eq!(state.strikes.len(), 1, "a month-old strike is forgotten");
    }

    fn crumb(pid: u32, start: Option<u64>) -> Breadcrumb {
        Breadcrumb {
            pid,
            process_start: start,
            device: "vulkan:0".into(),
            driver: Some("Linux 6.1".into()),
            driver_fingerprint: "a".into(),
            phase: "load".into(),
            engine: "whisper".into(),
            started_at: T,
        }
    }

    #[test]
    fn a_breadcrumb_from_a_dead_process_becomes_a_strike() {
        let dir = tempfile::tempdir().unwrap();
        let (inflight, state) = (dir.path().join("gpu-inflight"), dir.path().join("q.json"));
        // A child that has exited: its PID is no longer this process.
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        write_breadcrumb(&inflight, &crumb(pid, Some(1)));

        let strike = check_previous_run_in(&inflight, &state, T).expect("a strike");
        assert_eq!(strike.phase, "load");
        assert!(strike.cause.contains("GPU load"));
        assert!(!inflight.exists(), "the breadcrumb is consumed");
        assert_eq!(load_from(&state).strikes, vec![strike]);
        assert!(check_previous_run_in(&inflight, &state, T).is_none());
    }

    #[test]
    fn a_breadcrumb_from_a_live_process_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let (inflight, state) = (dir.path().join("gpu-inflight"), dir.path().join("q.json"));
        let me = std::process::id();
        write_breadcrumb(&inflight, &crumb(me, process_start(me)));
        assert!(check_previous_run_in(&inflight, &state, T).is_none());
        assert!(inflight.exists());
        assert!(!state.exists());
    }

    #[test]
    fn a_reused_pid_does_not_pass_for_the_writer() {
        let me = std::process::id();
        let start = process_start(me).expect("Linux /proc");
        assert!(process_alive(me, Some(start)));
        assert!(!process_alive(me, Some(start + 1)));
    }

    #[test]
    fn an_unreadable_breadcrumb_is_removed_without_a_strike() {
        let dir = tempfile::tempdir().unwrap();
        let (inflight, state) = (dir.path().join("gpu-inflight"), dir.path().join("q.json"));
        std::fs::write(&inflight, "{not json").unwrap();
        assert!(check_previous_run_in(&inflight, &state, T).is_none());
        assert!(!inflight.exists());
        assert!(!state.exists());
    }

    #[test]
    fn icd_libraries_change_the_fingerprint_when_updated() {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("libvulkan_test.so");
        std::fs::write(&lib, b"v1").unwrap();
        std::fs::write(
            dir.path().join("test_icd.json"),
            format!(r#"{{"ICD":{{"library_path":"{}"}}}}"#, lib.display()),
        )
        .unwrap();
        let before = vulkan_icd_libraries(&[dir.path()]);
        assert_eq!(before.len(), 1);
        std::fs::write(&lib, b"version 2").unwrap();
        assert_ne!(vulkan_icd_libraries(&[dir.path()]), before);
    }
}
