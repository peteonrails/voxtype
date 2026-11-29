//! `status --extended` reports the running daemon's own dictation setup.
//!
//! A real `voxtype daemon` runs against a scratch HOME and runtime directory.
//! Nothing loads or plays: the built-in hotkey, tray, OSD, audio cues,
//! history and the Omarchy panel link are off, and the cloud engine (Soniox)
//! has no key, so it fails to build and the daemon keeps running without it.
//! No D-Bus session bus is reachable from the scratch runtime directory, so
//! no notification reaches the desktop.
//!
//! The config file says Local; `VOXTYPE_DICTATION_SOURCE=cloud` in the
//! daemon's environment puts it on the cloud. `status`, run without that
//! variable, must report Cloud from the daemon (`live: true`), not Local
//! from the file.

#![cfg(target_os = "linux")]

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const CONFIG: &str = r#"
engine = "whisper"
state_file = "auto"

[whisper]
model = "/nonexistent/voxtype-test/ggml-missing.bin"
on_demand_loading = true

[soniox]
model = "stt-rt-v3"

[dictation]
source = "local"
local_engine = "whisper"
cloud_engine = "soniox"

[hotkey]
enabled = false

[osd]
enabled = false

[tray]
enabled = false

[omarchy]
link_settings_plugin = false

[audio.feedback]
enabled = false

[history]
enabled = false

[meeting]
enabled = false
"#;

/// A `voxtype` command confined to the scratch home.
fn voxtype(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_voxtype"));
    command
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("XDG_RUNTIME_DIR", home.join("run"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .stdin(Stdio::null());
    command
}

/// Kills the daemon when the test ends, passed or not.
struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn status_reports_the_daemons_env_pinned_setup() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    std::fs::create_dir_all(home.join("run")).unwrap();
    std::fs::create_dir_all(home.join("config/voxtype")).unwrap();
    std::fs::write(home.join("config/voxtype/config.toml"), CONFIG).unwrap();

    let mut daemon = Daemon(
        voxtype(home)
            .arg("daemon")
            .env("VOXTYPE_DICTATION_SOURCE", "cloud")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );

    let published = home.join("run/voxtype/dictation_status.json");
    let deadline = Instant::now() + Duration::from_secs(30);
    while !published.exists() {
        if let Some(status) = daemon.0.try_wait().unwrap() {
            let mut stderr = String::new();
            if let Some(mut pipe) = daemon.0.stderr.take() {
                use std::io::Read;
                let _ = pipe.read_to_string(&mut stderr);
            }
            panic!("the daemon exited ({status}) before publishing its setup:\n{stderr}");
        }
        assert!(
            Instant::now() < deadline,
            "the daemon did not publish {} within 30 s",
            published.display()
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    let output = voxtype(home)
        .args(["status", "--format", "json", "--extended"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let dictation = &json["dictation"];
    assert_eq!(dictation["live"], true, "{json}");
    assert_eq!(dictation["source"], "cloud", "{json}");
    assert_eq!(dictation["engine"], "soniox", "{json}");
    assert_eq!(dictation["local_engine"], "whisper", "{json}");
    assert_eq!(dictation["fell_back"], false, "{json}");

    // With the daemon gone, the config file answers, and says so.
    drop(daemon);
    let output = voxtype(home)
        .args(["status", "--format", "json", "--extended"])
        .output()
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["dictation"]["live"], false, "{json}");
    assert_eq!(json["dictation"]["source"], "local", "{json}");
}
