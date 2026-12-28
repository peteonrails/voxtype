//! Integration tests for zero-daemon `voxtype dictate` and pipeable
//! `voxtype transcribe`.
//!
//! Runs the compiled `voxtype` binary against isolated temporary
//! `XDG_RUNTIME_DIR` and config files so tests never touch the host's live
//! daemon or configuration.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use voxtype::dictate::{lock_path, probe_status, DictateLock, DictateState};

fn voxtype_bin() -> &'static str {
    env!("CARGO_BIN_EXE_voxtype")
}

fn base_cmd(runtime_dir: &Path, config_path: &Path) -> Command {
    let mut cmd = Command::new(voxtype_bin());
    cmd.env("XDG_RUNTIME_DIR", runtime_dir)
        .env_remove("VOXTYPE_CONFIG")
        .env_remove("VOXTYPE_ENGINE")
        .env_remove("VOXTYPE_MODEL")
        .env_remove("VOXTYPE_LANGUAGE")
        .arg("-c")
        .arg(config_path);
    cmd
}

fn write_test_config(dir: &Path, body: &str) -> std::path::PathBuf {
    let cfg = dir.join("config.toml");
    std::fs::write(&cfg, body).unwrap();
    cfg
}

fn voxtype_runtime_subdir(xdg_runtime: &Path) -> std::path::PathBuf {
    let sub = xdg_runtime.join("voxtype");
    std::fs::create_dir_all(&sub).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    sub
}

#[test]
fn dictate_status_stop_and_cancel_when_idle() {
    let tmp = TempDir::new().unwrap();
    let xdg = tmp.path().join("run");
    std::fs::create_dir_all(&xdg).unwrap();
    let cfg = write_test_config(tmp.path(), "");

    let status = base_cmd(&xdg, &cfg)
        .args(["dictate", "status"])
        .output()
        .unwrap();
    assert!(status.status.success(), "{:?}", status);
    assert_eq!(String::from_utf8_lossy(&status.stdout).trim(), "idle");

    let status_json = base_cmd(&xdg, &cfg)
        .args(["dictate", "status", "--json"])
        .output()
        .unwrap();
    assert!(status_json.status.success());
    assert_eq!(
        String::from_utf8_lossy(&status_json.stdout).trim(),
        r#"{"state":"idle"}"#
    );

    // stop and cancel when idle are clean no-ops (exit 0)
    let stop = base_cmd(&xdg, &cfg)
        .args(["dictate", "stop"])
        .output()
        .unwrap();
    assert!(stop.status.success(), "{:?}", stop);

    let cancel = base_cmd(&xdg, &cfg)
        .args(["dictate", "cancel"])
        .output()
        .unwrap();
    assert!(cancel.status.success(), "{:?}", cancel);

    // Primary `--oneshot` UX: both `voxtype --oneshot ...` and `voxtype record --oneshot ...`
    let oneshot_status = base_cmd(&xdg, &cfg)
        .args(["--oneshot", "status"])
        .output()
        .unwrap();
    assert!(oneshot_status.status.success(), "{:?}", oneshot_status);
    assert_eq!(
        String::from_utf8_lossy(&oneshot_status.stdout).trim(),
        "idle"
    );

    let oneshot_status_json = base_cmd(&xdg, &cfg)
        .args(["--oneshot", "status", "--format", "json"])
        .output()
        .unwrap();
    assert!(oneshot_status_json.status.success());
    assert_eq!(
        String::from_utf8_lossy(&oneshot_status_json.stdout).trim(),
        r#"{"state":"idle"}"#
    );

    let oneshot_stop = base_cmd(&xdg, &cfg)
        .args(["--oneshot", "record", "stop"])
        .output()
        .unwrap();
    assert!(oneshot_stop.status.success(), "{:?}", oneshot_stop);

    let oneshot_cancel = base_cmd(&xdg, &cfg)
        .args(["record", "--oneshot", "cancel"])
        .output()
        .unwrap();
    assert!(oneshot_cancel.status.success(), "{:?}", oneshot_cancel);
}

/// Spawn a child process that acquires an exclusive `flock` on `lock_file`,
/// writes its PID to the lock file, and records `INT` or `TERM` into
/// `signal_file` when signaled before releasing the lock and exiting 0.
///
/// Uses Python's stdlib `fcntl.flock` rather than the `flock(1)` CLI so the
/// test works in minimal environments (Nix build sandboxes, macOS) where
/// `util-linux` is absent.
fn spawn_lock_holder(
    lock_file: &Path,
    signal_file: &Path,
    int_delay_secs: f32,
) -> std::process::Child {
    let py = r#"
import fcntl, os, signal, sys, time

lock_path, sig_path, int_delay = sys.argv[1], sys.argv[2], float(sys.argv[3])
fd = os.open(lock_path, os.O_CREAT | os.O_RDWR, 0o600)
fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
os.ftruncate(fd, 0)
os.lseek(fd, 0, os.SEEK_SET)
os.write(fd, f"{os.getpid()}\n".encode())

received = None
def handle(signum, _frame):
    global received
    received = "INT" if signum == signal.SIGINT else "TERM"

signal.signal(signal.SIGINT, handle)
signal.signal(signal.SIGTERM, handle)

while received is None:
    time.sleep(0.02)

with open(sig_path, "w") as f:
    f.write(received + "\n")
if received == "INT" and int_delay > 0:
    time.sleep(int_delay)
os.close(fd)
"#;

    Command::new("python3")
        .arg("-c")
        .arg(py)
        .arg(lock_file)
        .arg(signal_file)
        .arg(format!("{int_delay_secs}"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn python3 lock holder")
}

#[test]
fn dictate_status_reports_recording_and_cancel_delivers_sigterm() {
    let tmp = TempDir::new().unwrap();
    let xdg = tmp.path().join("run");
    let rt = voxtype_runtime_subdir(&xdg);
    let cfg = write_test_config(tmp.path(), "");

    // Spawn a real child process holding dictate.lock with its own PID,
    // recording which signal terminated it into a marker file.
    let signal_file = tmp.path().join("received_signal.txt");
    let lock_file = lock_path(&rt);
    let mut holder = spawn_lock_holder(&lock_file, &signal_file, 0.0);

    // Wait until the helper holds the lock and published its PID.
    let deadline = Instant::now() + Duration::from_secs(3);
    while probe_status(&rt).unwrap() != DictateState::Recording
        || std::fs::read_to_string(&lock_file)
            .unwrap_or_default()
            .trim()
            .is_empty()
    {
        assert!(
            Instant::now() < deadline,
            "helper failed to lock dictate.lock"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    // `voxtype dictate status` reports "recording" (both text and JSON)
    let status = base_cmd(&xdg, &cfg)
        .args(["dictate", "status"])
        .output()
        .unwrap();
    assert!(status.status.success());
    assert_eq!(String::from_utf8_lossy(&status.stdout).trim(), "recording");

    let status_json = base_cmd(&xdg, &cfg)
        .args(["dictate", "status", "--json"])
        .output()
        .unwrap();
    assert!(status_json.status.success());
    assert_eq!(
        String::from_utf8_lossy(&status_json.stdout).trim(),
        r#"{"state":"recording"}"#
    );

    // `voxtype dictate start` while already recording is an idempotent no-op
    let dup_start = base_cmd(&xdg, &cfg)
        .args(["dictate", "start"])
        .output()
        .unwrap();
    assert!(dup_start.status.success(), "{:?}", dup_start);

    // `voxtype dictate cancel` sends SIGTERM and waits until the lock clears
    let cancel = base_cmd(&xdg, &cfg)
        .args(["dictate", "cancel"])
        .output()
        .unwrap();
    assert!(cancel.status.success(), "{:?}", cancel);

    let holder_status = holder.wait().unwrap();
    assert!(holder_status.success());
    assert_eq!(
        std::fs::read_to_string(&signal_file).unwrap().trim(),
        "TERM"
    );
    assert_eq!(probe_status(&rt).unwrap(), DictateState::Idle);
}

#[test]
fn dictate_stop_and_toggle_deliver_sigint_and_wait_for_unlock() {
    let tmp = TempDir::new().unwrap();
    let xdg = tmp.path().join("run");
    let rt = voxtype_runtime_subdir(&xdg);
    let cfg = write_test_config(tmp.path(), "");

    let signal_file = tmp.path().join("received_signal.txt");
    let lock_file = lock_path(&rt);
    let mut holder = spawn_lock_holder(&lock_file, &signal_file, 0.05);

    let deadline = Instant::now() + Duration::from_secs(3);
    while probe_status(&rt).unwrap() != DictateState::Recording
        || std::fs::read_to_string(&lock_file)
            .unwrap_or_default()
            .trim()
            .is_empty()
    {
        assert!(
            Instant::now() < deadline,
            "helper failed to lock dictate.lock"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    // `voxtype dictate toggle` while recording behaves like `stop` (SIGINT)
    let toggle = base_cmd(&xdg, &cfg)
        .args(["dictate", "toggle"])
        .output()
        .unwrap();
    assert!(toggle.status.success(), "{:?}", toggle);

    let holder_status = holder.wait().unwrap();
    assert!(holder_status.success());
    assert_eq!(std::fs::read_to_string(&signal_file).unwrap().trim(), "INT");
    assert_eq!(probe_status(&rt).unwrap(), DictateState::Idle);
}

#[test]
fn dictate_stop_waits_for_pid_instead_of_reading_stale_pid() {
    let tmp = TempDir::new().unwrap();
    let xdg = tmp.path().join("run");
    let rt = voxtype_runtime_subdir(&xdg);
    let cfg = write_test_config(tmp.path(), "");

    // Acquire dictate.lock in this test process (which truncates any stale PID),
    // spawn `voxtype dictate stop` BEFORE writing a PID, then publish a real
    // child PID and release the lock once the child receives SIGINT.
    let signal_file = tmp.path().join("sig.txt");
    let mut dummy_worker = Command::new("bash")
        .arg("-c")
        .arg(format!(
            "trap 'printf \"INT\\n\" > \"{}\"; exit 0' INT; while :; do sleep 0.02; done",
            signal_file.display()
        ))
        .spawn()
        .unwrap();

    let lock = DictateLock::try_acquire(&rt).unwrap().unwrap();
    let stop_child = base_cmd(&xdg, &cfg)
        .args(["dictate", "stop"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    // Publish the real PID after `stop` has already started waiting on the
    // empty lockfile.
    std::thread::sleep(Duration::from_millis(50));
    lock.write_pid(dummy_worker.id()).unwrap();

    // Once dummy_worker exits on SIGINT, release the recording lock.
    let wstatus = dummy_worker.wait().unwrap();
    assert!(wstatus.success());
    drop(lock);

    let stop_out = stop_child.wait_with_output().unwrap();
    assert!(
        stop_out.status.success(),
        "stop failed: stderr={}",
        String::from_utf8_lossy(&stop_out.stderr)
    );
    assert_eq!(std::fs::read_to_string(&signal_file).unwrap().trim(), "INT");
}

#[test]
fn transcribe_stdin_raw_silence_with_plain_produces_clean_empty_stdout() {
    let tmp = TempDir::new().unwrap();
    let xdg = tmp.path().join("run");
    std::fs::create_dir_all(&xdg).unwrap();
    let cfg = write_test_config(
        tmp.path(),
        r#"
[vad]
enabled = true
backend = "energy"
"#,
    );

    // 1 second of 16 kHz mono s16le silence (32,000 zero bytes)
    let silence_pcm = vec![0u8; 32_000];

    let mut child = base_cmd(&xdg, &cfg)
        .args(["transcribe", "--raw", "--plain", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(&silence_pcm)
        .unwrap();
    drop(child.stdin.take());

    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "transcribe --raw --plain - failed: stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stdout.is_empty(),
        "stdout must be pure (empty on silence) with --plain, got: {:?}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn transcribe_stdin_wav_silence_auto_detects_wav_and_quiet_keeps_stdout_clean() {
    let tmp = TempDir::new().unwrap();
    let xdg = tmp.path().join("run");
    std::fs::create_dir_all(&xdg).unwrap();
    let cfg = write_test_config(
        tmp.path(),
        r#"
[vad]
enabled = true
backend = "energy"
"#,
    );

    // Build a valid 1-second silent WAV in memory
    let mut wav_bytes = Vec::new();
    {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 16000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::new(std::io::Cursor::new(&mut wav_bytes), spec).unwrap();
        for _ in 0..16_000 {
            writer.write_sample(0i16).unwrap();
        }
        writer.finalize().unwrap();
    }

    let mut child = base_cmd(&xdg, &cfg)
        .args(["-q", "transcribe", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    child.stdin.as_mut().unwrap().write_all(&wav_bytes).unwrap();
    drop(child.stdin.take());

    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "WAV stdin transcribe failed: stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stdout.is_empty(),
        "stdout must not leak diagnostics under -q, got: {:?}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn transcribe_stdin_non_wav_without_raw_prints_helpful_error() {
    let tmp = TempDir::new().unwrap();
    let xdg = tmp.path().join("run");
    std::fs::create_dir_all(&xdg).unwrap();
    let cfg = write_test_config(tmp.path(), "");

    let mut child = base_cmd(&xdg, &cfg)
        .args(["transcribe", "--plain", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    child.stdin.as_mut().unwrap().write_all(&[0u8; 64]).unwrap();
    drop(child.stdin.take());

    let output = child.wait_with_output().unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("--raw"),
        "expected helpful --raw hint on stderr, got: {stderr}"
    );
}

#[test]
fn oneshot_record_toggle_signals_sigint_and_requires_flag_for_stdout() {
    let tmp = TempDir::new().unwrap();
    let xdg = tmp.path().join("run");
    let rt = voxtype_runtime_subdir(&xdg);
    let cfg = write_test_config(tmp.path(), "");

    // Passing --stdout to `record start` without --oneshot fails with guidance
    let bad = base_cmd(&xdg, &cfg)
        .args(["record", "start", "--stdout"])
        .output()
        .unwrap();
    assert!(!bad.status.success());
    let bad_err = String::from_utf8_lossy(&bad.stderr);
    assert!(
        bad_err.contains("--oneshot"),
        "expected --oneshot guidance on stderr, got: {bad_err}"
    );

    // `voxtype --oneshot record toggle` while locked signals SIGINT and waits for unlock
    let signal_file = tmp.path().join("oneshot_sig.txt");
    let lock_file = lock_path(&rt);
    let mut holder = spawn_lock_holder(&lock_file, &signal_file, 0.0);

    let deadline = Instant::now() + Duration::from_secs(3);
    while probe_status(&rt).unwrap() != DictateState::Recording
        || std::fs::read_to_string(&lock_file)
            .unwrap_or_default()
            .trim()
            .is_empty()
    {
        assert!(
            Instant::now() < deadline,
            "helper failed to lock dictate.lock"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    let status = base_cmd(&xdg, &cfg)
        .args(["--oneshot", "status"])
        .output()
        .unwrap();
    assert!(status.status.success());
    assert_eq!(String::from_utf8_lossy(&status.stdout).trim(), "recording");

    let toggle = base_cmd(&xdg, &cfg)
        .args(["record", "--oneshot", "toggle"])
        .output()
        .unwrap();
    assert!(toggle.status.success(), "{:?}", toggle);

    assert!(holder.wait().unwrap().success());
    assert_eq!(std::fs::read_to_string(&signal_file).unwrap().trim(), "INT");
    assert_eq!(probe_status(&rt).unwrap(), DictateState::Idle);
}
