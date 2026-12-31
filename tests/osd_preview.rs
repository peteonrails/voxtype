//! `voxtype osd preview` against the real binary, with a stand-in frontend.
//!
//! The unit tests in `src/osd/preview.rs` cover the pieces. This test runs
//! the shipped command line end to end in a sandboxed environment and checks
//! the guarantees from outside the process, where they cannot be faked by the
//! code under test: no audio device is open while it runs, the user's config
//! file is untouched, the daemon's runtime files are never created, the
//! frontend receives the requested appearance through a private socket, and
//! nothing is left behind afterwards.
#![cfg(target_os = "linux")]

use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use voxtype::audio::levels::{AudioFrame, FRAME_BYTES};

/// A temp dir under /tmp: socket paths are limited to about 100 bytes and
/// TMPDIR is often longer than that.
fn short_tempdir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("vxp")
        .tempdir_in("/tmp")
        .unwrap()
}

/// An isolated copy (or hard link) of the `voxtype` binary in a private
/// directory with no sibling `voxtype-osd-*` binaries.
///
/// `SystemProbe::find_voxtype_binary` checks `current_exe()`'s directory and
/// its parent before falling back to `$PATH`. When `cargo test` builds all
/// binaries together, `CARGO_BIN_EXE_voxtype` sits in `target/debug/` next to
/// the real `voxtype-osd-*` binaries, which would otherwise shadow the test's
/// stand-in frontends on `$PATH` (#1272).
struct IsolatedExe {
    _dir: tempfile::TempDir,
    path: PathBuf,
}

impl IsolatedExe {
    fn new() -> Self {
        let base = option_env!("CARGO_TARGET_TMPDIR")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(std::env::temp_dir);
        let dir = tempfile::Builder::new()
            .prefix("vxp-exe")
            .tempdir_in(base)
            .unwrap();
        // Nest one level so both ancestors checked by `packaged_binary`
        // (`dir/bin` and `dir`) stay inside this empty temp directory.
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let path = bin_dir.join("voxtype");
        let src = Path::new(env!("CARGO_BIN_EXE_voxtype"));
        if std::fs::hard_link(src, &path).is_err() {
            std::fs::copy(src, &path).unwrap();
        }
        Self { _dir: dir, path }
    }
}

/// A PATH holding only `bin_dir`, with the few tools the stand-in frontends
/// use linked into it. Never the system directories: a host with Voxtype
/// installed has real OSD frontends in /usr/bin, and a test must only ever
/// find its stand-ins.
fn sandbox_path(bin_dir: &Path) -> String {
    let host_path = std::env::var_os("PATH").unwrap_or_default();
    for tool in ["sh", "sleep", "env", "grep", "sed", "mv", "cat"] {
        let link = bin_dir.join(tool);
        if link.exists() {
            continue;
        }
        let target = std::env::split_paths(&host_path)
            .chain(["/usr/bin", "/bin"].into_iter().map(PathBuf::from))
            .map(|d| d.join(tool))
            .find(|p| p.is_file())
            .unwrap_or_else(|| panic!("{tool} not found"));
        std::os::unix::fs::symlink(target, link).unwrap();
    }
    bin_dir.display().to_string()
}

fn wait_for(path: &Path) -> String {
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if let Ok(s) = std::fs::read_to_string(path) {
            if s.ends_with("done\n") {
                return s;
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("{} was never written", path.display());
}

fn process_alive(pid: i32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => !stat
            .rsplit(')')
            .next()
            .is_some_and(|rest| rest.trim_start().starts_with('Z')),
        Err(_) => false,
    }
}

fn dir_listing(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

#[test]
fn preview_runs_hermetically_and_cleans_up() {
    let root = short_tempdir();
    let home = root.path().join("home");
    let config_home = root.path().join("config");
    let runtime = root.path().join("runtime");
    let bin_dir = root.path().join("bin");
    let out_dir = root.path().join("out");
    for d in [&home, &config_home, &runtime, &bin_dir, &out_dir] {
        std::fs::create_dir_all(d).unwrap();
    }
    // XDG_RUNTIME_DIR must be private (0700) like the real one.
    std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700)).unwrap();

    // The user's config: the preview may read it but must never change it.
    let user_config_dir = config_home.join("voxtype");
    std::fs::create_dir_all(&user_config_dir).unwrap();
    let user_config = user_config_dir.join("config.toml");
    let original = "[osd]\nposition = \"bottom-right\"\nopacity = 0.5\nenabled = false\n";
    std::fs::write(&user_config, original).unwrap();
    let mtime = std::fs::metadata(&user_config).unwrap().modified().unwrap();
    let config_dir_before = dir_listing(&user_config_dir);

    // Stand-in for voxtype-osd-gtk4: record how it was launched, then wait.
    let record = out_dir.join("launch.txt");
    let frontend = bin_dir.join("voxtype-osd-gtk4");
    std::fs::write(
        &frontend,
        format!(
            "#!/bin/sh\n\
             {{ echo \"pid=$$\"; for a in \"$@\"; do echo \"arg=$a\"; done; \
                env | grep '^VOXTYPE_' | sed 's/^/env=/'; echo done; }} > {tmp}\n\
             mv {tmp} {record}\n\
             exec sleep 60\n",
            tmp = out_dir.join("launch.tmp").display(),
            record = record.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&frontend, std::fs::Permissions::from_mode(0o755)).unwrap();

    let exe = IsolatedExe::new();
    let path = sandbox_path(&bin_dir);
    let mut child = Command::new(&exe.path)
        .args([
            "osd",
            "preview",
            "--frontend",
            "gtk4",
            "--position",
            "top-left",
            "--width-px",
            "640",
            "--opacity",
            "0.8",
            "--duration",
            "60",
        ])
        .env_clear()
        .env("PATH", &path)
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &config_home)
        .env("XDG_RUNTIME_DIR", &runtime)
        // A hostile environment must not leak into the preview.
        .env("VOXTYPE_OSD_WIDTH", "9999")
        .env("VOXTYPE_OSD_SOCKET", "/run/user/0/voxtype/audio.sock")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn voxtype");
    let preview_pid = child.id() as i32;

    let launch = wait_for(&record);
    let args: Vec<&str> = launch
        .lines()
        .filter_map(|l| l.strip_prefix("arg="))
        .collect();
    let env_lines: Vec<&str> = launch
        .lines()
        .filter_map(|l| l.strip_prefix("env="))
        .collect();
    let frontend_pid: i32 = launch
        .lines()
        .find_map(|l| l.strip_prefix("pid="))
        .unwrap()
        .parse()
        .unwrap();

    // The frontend was pointed at a private config and socket.
    let flag_value = |flag: &str| -> PathBuf {
        let i = args.iter().position(|a| *a == flag).expect(flag);
        PathBuf::from(args[i + 1])
    };
    let preview_config = flag_value("--config");
    let preview_socket = flag_value("--socket");
    let session_dir = preview_socket.parent().unwrap().to_path_buf();
    assert!(session_dir.starts_with(runtime.join("voxtype")));
    assert!(session_dir
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("osd-preview-"));
    assert_ne!(preview_socket, runtime.join("voxtype/audio.sock"));
    assert_ne!(preview_config, user_config);
    assert!(
        !env_lines
            .iter()
            .any(|l| l.starts_with("VOXTYPE_OSD_WIDTH") || l.starts_with("VOXTYPE_OSD_SOCKET")),
        "user overrides leaked into the frontend: {env_lines:?}"
    );

    // The overrides arrive through the throwaway config; the rest of the
    // user's [osd] section is the base, and enabled is forced on.
    let doc: toml::Value = toml::from_str(&std::fs::read_to_string(&preview_config).unwrap())
        .expect("throwaway config parses");
    let osd = &doc["osd"];
    assert_eq!(osd["position"].as_str(), Some("top-left"));
    assert_eq!(osd["width_px"].as_integer(), Some(640));
    assert!((osd["opacity"].as_float().unwrap() - 0.8).abs() < 1e-6);
    assert_eq!(osd["enabled"].as_bool(), Some(true));

    // The socket serves real frames in the daemon's wire format.
    let mut client = UnixStream::connect(&preview_socket).expect("connect to preview socket");
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut frame_bytes = [0u8; FRAME_BYTES];
    client.read_exact(&mut frame_bytes).unwrap();
    let frame = AudioFrame::from_bytes(&frame_bytes);
    assert_eq!(frame.seq, 0);
    assert!(frame.min <= frame.max);
    drop(client);

    // No audio device is open in the preview process.
    let open: Vec<PathBuf> = std::fs::read_dir(format!("/proc/{preview_pid}/fd"))
        .unwrap()
        .flatten()
        .filter_map(|e| std::fs::read_link(e.path()).ok())
        .collect();
    assert!(
        !open.iter().any(|p| p.starts_with("/dev/snd")),
        "preview holds an audio device: {open:?}"
    );

    // The daemon's runtime files were never created: only the session
    // directory and the preview's own lock and PID files exist.
    let runtime_listing = dir_listing(&runtime.join("voxtype"));
    let mut expected = vec![
        "osd-preview.lock".to_string(),
        "osd-preview.pid".to_string(),
        session_dir
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned(),
    ];
    expected.sort();
    assert_eq!(
        runtime_listing, expected,
        "preview wrote outside its session directory"
    );

    // Stop it the way a settings app or a shell would.
    unsafe { libc::kill(preview_pid, libc::SIGTERM) };
    let deadline = Instant::now() + Duration::from_secs(15);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "preview ignored SIGTERM");
        std::thread::sleep(Duration::from_millis(25));
    };
    assert!(status.success(), "preview exited with {status}");

    assert!(!process_alive(frontend_pid), "frontend left running");
    assert!(!session_dir.exists(), "session directory left behind");
    assert_eq!(
        dir_listing(&runtime.join("voxtype")),
        vec!["osd-preview.lock".to_string()],
        "runtime directory not clean (the lock file is kept on purpose)"
    );

    // The user's config was never touched.
    assert_eq!(std::fs::read_to_string(&user_config).unwrap(), original);
    assert_eq!(
        std::fs::metadata(&user_config).unwrap().modified().unwrap(),
        mtime
    );
    assert_eq!(dir_listing(&user_config_dir), config_dir_before);
}

#[test]
fn preview_names_the_missing_frontend_instead_of_substituting_one() {
    let root = short_tempdir();
    let runtime = root.path().join("runtime");
    std::fs::create_dir_all(&runtime).unwrap();
    // Only the native frontend exists; asking for gtk4 must fail, not
    // silently show something else.
    let bin_dir = root.path().join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    std::fs::write(bin_dir.join("voxtype-osd-native"), "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(
        bin_dir.join("voxtype-osd-native"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();

    let exe = IsolatedExe::new();
    let output = Command::new(&exe.path)
        .args(["osd", "preview", "--frontend", "gtk4", "--duration", "5"])
        .env_clear()
        .env("PATH", sandbox_path(&bin_dir))
        .env("HOME", root.path())
        .env("XDG_CONFIG_HOME", root.path().join("config"))
        .env("XDG_RUNTIME_DIR", &runtime)
        .output()
        .expect("run voxtype");

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("voxtype-osd-gtk4"), "stderr: {stderr}");
    assert!(stderr.contains("--frontend"), "stderr: {stderr}");
    // Nothing was created for a preview that never started.
    assert!(!runtime.join("voxtype").exists() || dir_listing(&runtime.join("voxtype")).is_empty());
}

#[test]
fn preview_rejects_bad_values_before_starting_anything() {
    let exe = IsolatedExe::new();
    for (flag, value) in [
        ("--layout", "round"),
        ("--position", "middle"),
        ("--palette", "neon"),
        ("--frontend", "x11"),
    ] {
        let output = Command::new(&exe.path)
            .args(["osd", "preview", flag, value])
            .env_clear()
            .env("PATH", "/nonexistent")
            .output()
            .expect("run voxtype");
        assert!(!output.status.success(), "{flag} {value} was accepted");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("possible values"), "{flag}: {stderr}");
    }

    let output = Command::new(&exe.path)
        .args(["osd", "preview", "--opacity", "1.5", "--duration", "1"])
        .env_clear()
        .env("PATH", "/nonexistent")
        .output()
        .expect("run voxtype");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--opacity"));
}

/// A private HOME, config and runtime directory, with a stand-in gtk4
/// frontend that records its PID and then sleeps.
struct Sandbox {
    root: tempfile::TempDir,
    exe: IsolatedExe,
}

impl Sandbox {
    fn new() -> Self {
        let root = short_tempdir();
        for d in ["home", "config", "runtime", "bin", "out"] {
            std::fs::create_dir_all(root.path().join(d)).unwrap();
        }
        std::fs::set_permissions(
            root.path().join("runtime"),
            std::fs::Permissions::from_mode(0o700),
        )
        .unwrap();
        let frontend = root.path().join("bin/voxtype-osd-gtk4");
        std::fs::write(
            &frontend,
            format!(
                "#!/bin/sh\necho $$ >> {}\nexec sleep 60\n",
                root.path().join("out/frontends").display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&frontend, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self {
            root,
            exe: IsolatedExe::new(),
        }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.path().join(rel)
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(&self.exe.path);
        cmd.args(args)
            .env_clear()
            .env("PATH", sandbox_path(&self.path("bin")))
            .env("HOME", self.path("home"))
            .env("XDG_CONFIG_HOME", self.path("config"))
            .env("XDG_RUNTIME_DIR", self.path("runtime"))
            .stdin(Stdio::null());
        cmd
    }

    fn spawn_preview(&self) -> std::process::Child {
        self.command(&["osd", "preview", "--frontend", "gtk4", "--duration", "60"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn voxtype")
    }

    /// PIDs of the frontends started so far, waiting for at least `count`.
    fn frontends(&self, count: usize) -> Vec<i32> {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let pids: Vec<i32> = std::fs::read_to_string(self.path("out/frontends"))
                .unwrap_or_default()
                .lines()
                .filter_map(|l| l.trim().parse().ok())
                .collect();
            if pids.len() >= count {
                return pids;
            }
            assert!(Instant::now() < deadline, "frontend {count} never started");
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    /// Pretend a daemon is running (this test process) in `state`.
    fn fake_daemon(&self, state: &str) {
        let dir = self.path("runtime/voxtype");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("voxtype.lock"), std::process::id().to_string()).unwrap();
        std::fs::write(dir.join("state"), state).unwrap();
    }
}

fn wait_exit(child: &mut std::process::Child) -> std::process::ExitStatus {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        assert!(Instant::now() < deadline, "preview did not exit");
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn wait_dead(pid: i32) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while process_alive(pid) {
        assert!(Instant::now() < deadline, "process {pid} left running");
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn a_second_preview_replaces_the_first_and_stop_dismisses_it() {
    let sandbox = Sandbox::new();
    let mut first = sandbox.spawn_preview();
    let first_frontend = sandbox.frontends(1)[0];

    let mut second = sandbox.spawn_preview();
    let second_frontend = sandbox.frontends(2)[1];
    assert!(wait_exit(&mut first).success(), "replaced preview failed");
    wait_dead(first_frontend);
    assert!(process_alive(second_frontend), "replacement is not showing");

    let stop = sandbox
        .command(&["osd", "preview", "--stop"])
        .output()
        .unwrap();
    assert!(stop.status.success());
    assert!(String::from_utf8_lossy(&stop.stdout).contains("stopped"));
    assert!(wait_exit(&mut second).success());
    wait_dead(second_frontend);

    let again = sandbox
        .command(&["osd", "preview", "--stop"])
        .output()
        .unwrap();
    assert!(again.status.success());
    assert!(String::from_utf8_lossy(&again.stdout).contains("No OSD preview is running"));
}

#[test]
fn the_duration_closes_the_sample() {
    let sandbox = Sandbox::new();
    let mut child = sandbox
        .command(&["osd", "preview", "--frontend", "gtk4", "--duration", "0.5"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let frontend = sandbox.frontends(1)[0];
    assert!(wait_exit(&mut child).success());
    wait_dead(frontend);
}

#[test]
fn a_preview_refuses_to_start_while_dictating() {
    let sandbox = Sandbox::new();
    sandbox.fake_daemon("recording");
    let output = sandbox
        .command(&["osd", "preview", "--frontend", "gtk4"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("while Voxtype is recording"), "{stderr}");
    assert!(
        !sandbox.path("out/frontends").exists(),
        "a frontend started"
    );
}

#[test]
fn starting_to_dictate_closes_a_sample() {
    let sandbox = Sandbox::new();
    sandbox.fake_daemon("idle");
    let mut child = sandbox.spawn_preview();
    let frontend = sandbox.frontends(1)[0];
    sandbox.fake_daemon("transcribing");
    assert!(wait_exit(&mut child).success());
    wait_dead(frontend);
}

#[test]
fn probe_reports_without_showing_anything() {
    let sandbox = Sandbox::new();
    let output = sandbox
        .command(&["osd", "preview", "--probe", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    // No WAYLAND_DISPLAY in the sandbox.
    assert_eq!(report["available"], false);
    assert_eq!(report["session"]["wayland"], false);
    assert!(report["reason"].as_str().unwrap().contains("Wayland"));
    assert!(
        !sandbox.path("out/frontends").exists(),
        "a frontend started"
    );
}

#[test]
fn preview_native_passes_private_state_and_runtime_dir() {
    let root = short_tempdir();
    let home = root.path().join("home");
    let config_home = root.path().join("config");
    let runtime = root.path().join("runtime");
    let bin_dir = root.path().join("bin");
    let out_dir = root.path().join("out");
    for d in [&home, &config_home, &runtime, &bin_dir, &out_dir] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700)).unwrap();

    // Stand-in for voxtype-osd-native: record args and VOXTYPE_* env vars, then wait.
    let record = out_dir.join("launch.txt");
    let frontend = bin_dir.join("voxtype-osd-native");
    std::fs::write(
        &frontend,
        format!(
            "#!/bin/sh\n\
             {{ echo \"pid=$$\"; for a in \"$@\"; do echo \"arg=$a\"; done; \
                env | grep '^VOXTYPE_' | sed 's/^/env=/'; echo done; }} > {tmp}\n\
             mv {tmp} {record}\n\
             exec sleep 60\n",
            tmp = out_dir.join("launch.tmp").display(),
            record = record.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&frontend, std::fs::Permissions::from_mode(0o755)).unwrap();

    let exe = IsolatedExe::new();
    let path = sandbox_path(&bin_dir);
    let mut child = Command::new(&exe.path)
        .args(["osd", "preview", "--frontend", "native", "--duration", "60"])
        .env_clear()
        .env("PATH", &path)
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &config_home)
        .env("XDG_RUNTIME_DIR", &runtime)
        // Hostile parent env values must be replaced or scrubbed.
        .env("VOXTYPE_OSD_STATE_FILE", "/run/user/0/voxtype/state")
        .env("VOXTYPE_OSD_RUNTIME_DIR", "/run/user/0/voxtype")
        .env("VOXTYPE_OSD_SOCKET", "/run/user/0/voxtype/audio.sock")
        .env("VOXTYPE_OSD_STYLE", "evil-style")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn voxtype");
    let preview_pid = child.id() as i32;

    let launch = wait_for(&record);
    let args: Vec<&str> = launch
        .lines()
        .filter_map(|l| l.strip_prefix("arg="))
        .collect();
    let env_lines: Vec<&str> = launch
        .lines()
        .filter_map(|l| l.strip_prefix("env="))
        .collect();
    let frontend_pid: i32 = launch
        .lines()
        .find_map(|l| l.strip_prefix("pid="))
        .unwrap()
        .parse()
        .unwrap();

    let flag_value = |flag: &str| -> PathBuf {
        let i = args.iter().position(|a| *a == flag).expect(flag);
        PathBuf::from(args[i + 1])
    };
    let preview_config = flag_value("--config");
    let preview_socket = flag_value("--socket");
    let session_dir = preview_socket.parent().unwrap().to_path_buf();
    assert!(session_dir.starts_with(runtime.join("voxtype")));
    assert_eq!(preview_config, session_dir.join("config.toml"));

    let env_value = |key: &str| -> Option<PathBuf> {
        let prefix = format!("{key}=");
        env_lines
            .iter()
            .find_map(|l| l.strip_prefix(&prefix))
            .map(PathBuf::from)
    };
    let state_file = env_value("VOXTYPE_OSD_STATE_FILE")
        .expect("VOXTYPE_OSD_STATE_FILE must be passed to native frontend");
    let runtime_dir = env_value("VOXTYPE_OSD_RUNTIME_DIR")
        .expect("VOXTYPE_OSD_RUNTIME_DIR must be passed to native frontend");

    assert_eq!(runtime_dir, session_dir);
    assert_eq!(state_file, session_dir.join("state"));
    assert_eq!(
        std::fs::read_to_string(&state_file).unwrap().trim(),
        "recording"
    );
    assert!(
        !env_lines
            .iter()
            .any(|l| l.starts_with("VOXTYPE_OSD_SOCKET=") || l.starts_with("VOXTYPE_OSD_STYLE=")),
        "user overrides leaked into native frontend: {env_lines:?}"
    );

    unsafe { libc::kill(preview_pid, libc::SIGTERM) };
    assert!(wait_exit(&mut child).success());
    wait_dead(frontend_pid);
    assert!(!session_dir.exists(), "session directory left behind");
}
