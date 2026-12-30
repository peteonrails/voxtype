//! The GTK4 settings window (`voxtype-meetings-gtk4 --settings`), headless:
//! GTK's Broadway backend draws into a private `gtk4-broadwayd`, the window
//! reads and writes an isolated config through the real `voxtype` CLI, and
//! reports what it shows as JSON before quitting. Skips when gtk4-broadwayd
//! is missing. Set `VOXTYPE_SETTINGS_GTK4_SHOT_DIR` to also save each window
//! as a PNG.

#![cfg(all(unix, feature = "meetings-gtk4"))]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

struct Broadway(std::process::Child);

impl Drop for Broadway {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn broadway(runtime: &Path, display: u32) -> Option<Broadway> {
    let child = Command::new("gtk4-broadwayd")
        .arg(format!(":{display}"))
        .env("XDG_RUNTIME_DIR", runtime)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    std::thread::sleep(Duration::from_millis(500));
    Some(Broadway(child))
}

/// A private home with `config` as its config.toml, and a Broadway display.
struct Home {
    dir: tempfile::TempDir,
    display: u32,
    _broadway: Broadway,
}

impl Home {
    fn new(display: u32, config: &str) -> Option<Self> {
        let dir = tempfile::tempdir().unwrap();
        let runtime = dir.path().join("run");
        std::fs::create_dir_all(&runtime).unwrap();
        std::fs::create_dir_all(dir.path().join("config/voxtype")).unwrap();
        std::fs::write(dir.path().join("config/voxtype/config.toml"), config).unwrap();
        let broadway = broadway(&runtime, display)?;
        Some(Home {
            dir,
            display,
            _broadway: broadway,
        })
    }

    fn config(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("config/voxtype/config.toml")).unwrap()
    }

    /// Run the window past the first-run choice (a fresh home has no
    /// model and no cloud setup), take `steps`, and return its report.
    fn run(&self, cli: &Path, args: &[&str], steps: &str, shot: &str) -> serde_json::Value {
        self.run_raw(cli, args, &format!("click:firstRunLater;{steps}"), shot)
    }

    /// Run the window with `args`, take `steps`, and return its report.
    fn run_raw(&self, cli: &Path, args: &[&str], steps: &str, shot: &str) -> serde_json::Value {
        let root = self.dir.path();
        let out = Command::new(env!("CARGO_BIN_EXE_voxtype-meetings-gtk4"))
            .arg("--settings")
            .args(args)
            .env("GDK_BACKEND", "broadway")
            .env("BROADWAY_DISPLAY", format!(":{}", self.display))
            .env("XDG_RUNTIME_DIR", root.join("run"))
            .env("HOME", root)
            .env("XDG_DATA_HOME", root.join("data"))
            .env("XDG_CONFIG_HOME", root.join("config"))
            .env("XDG_CURRENT_DESKTOP", "GNOME")
            .env("VOXTYPE_SETTINGS_CLI", cli)
            .env("VOXTYPE_MEETINGS_GTK4_SMOKE", "4")
            .env("VOXTYPE_SETTINGS_SMOKE_STEPS", steps)
            .envs(std::env::var_os("VOXTYPE_SETTINGS_GTK4_SHOT_DIR").map(|d| {
                (
                    "VOXTYPE_MEETINGS_GTK4_SHOT",
                    PathBuf::from(d).join(format!("settings-{shot}.png")),
                )
            }))
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DISPLAY")
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env_remove("HYPRLAND_INSTANCE_SIGNATURE")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        let line = stdout
            .lines()
            .rfind(|l| l.starts_with('{'))
            .unwrap_or_else(|| panic!("no report: {stdout}"));
        serde_json::from_str(line).unwrap()
    }
}

fn cli() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_voxtype"))
}

fn widgets(report: &serde_json::Value) -> Vec<String> {
    report["widgets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn basics_and_the_legacy_engine_alias_show_the_local_setup() {
    let Some(home) = Home::new(51, "engine = \"whisper\"\n") else {
        eprintln!("skipping: gtk4-broadwayd is not available");
        return;
    };
    let report = home.run(&cli(), &[], "", "basics");
    assert_eq!(report["screen"], "settings", "{report}");
    assert_eq!(report["section"], "Basics");
    assert_eq!(report["schema_error"], "");
    let sections = report["sections"].as_array().unwrap();
    assert_eq!(&sections[..4], &["Basics", "Local", "Cloud", "Profiles"]);
    let w = widgets(&report);
    for name in ["source:local", "source:cloud"] {
        assert!(w.iter().any(|widget| widget == name), "{name}: {w:?}");
    }
    assert_eq!(report["banner"], serde_json::Value::Null);
    assert_eq!(report["header_in_use"], serde_json::Value::Null);

    let local = home.run(&cli(), &["--section", "Engine"], "", "local");
    assert_eq!(local["section"], "Local", "{local}");
    let w = widgets(&local);
    for name in ["localBackendInfo", "localModelFamilyFilter"] {
        assert!(w.iter().any(|widget| widget == name), "{name}: {w:?}");
    }
    assert!(!w.iter().any(|widget| widget == "dictation.local_engine"));
    assert!(!w.iter().any(|widget| widget == "dictation.source"));
}

#[test]
fn a_running_voxtype_says_which_setup_it_uses() {
    let config = "engine = \"whisper\"\n[dictation]\nsource = \"cloud\"\n\
                  local_engine = \"whisper\"\ncloud_engine = \"soniox\"\n";
    let Some(home) = Home::new(59, config) else {
        return;
    };
    // The real CLI, with `status` answering as a running daemon would.
    let shim = home.dir.path().join("voxtype-running");
    std::fs::write(
        &shim,
        format!(
            "#!/bin/sh\ncase \"$*\" in *\"status --format json --extended\"*) \
             echo '{{\"class\":\"idle\",\"dictation\":{{\"source\":\"cloud\",\
             \"engine\":\"soniox\",\"model\":\"stt-rt-v3\",\"local_engine\":\"whisper\",\
             \"cloud_engine\":\"soniox\",\"fell_back\":false,\"live\":true}}}}'; \
             exit 0;; esac\nexec '{}' \"$@\"\n",
            cli().display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
    let report = home.run(&shim, &[], "", "in-use");
    assert_eq!(
        report["header_in_use"], "Dictating: Cloud (Soniox)",
        "{report}"
    );
    assert!(widgets(&report).contains(&"headerInUse".to_string()));
    assert_eq!(report["section"], "Basics");
    assert_eq!(report["setup"], "cloud", "{report}");
}

#[test]
fn cloud_with_no_provider_waits_for_one_then_flips() {
    let Some(home) = Home::new(52, "engine = \"whisper\"\n") else {
        return;
    };
    let report = home.run(
        &cli(),
        &[],
        "click:source:cloud;click:provider:soniox",
        "cloud",
    );
    assert_eq!(report["setup"], "cloud", "{report}");
    assert_eq!(report["errors"], serde_json::json!({}), "{report}");
    let config = home.config();
    assert!(config.contains("cloud_engine = \"soniox\""), "{config}");
    assert!(config.contains("source = \"cloud\""), "{config}");
    assert!(config.contains("local_engine = \"whisper\""), "{config}");
    // The setups are live: no restart is owed.
    assert_eq!(report["banner"], serde_json::Value::Null, "{report}");
}

#[test]
fn a_restart_setting_raises_the_banner() {
    let Some(home) = Home::new(53, "engine = \"whisper\"\n") else {
        return;
    };
    let report = home.run(
        &cli(),
        &["--section", "Audio"],
        "type:audio.device=USB Mic",
        "banner",
    );
    assert!(home.config().contains("device = \"USB Mic\""));
    let banner = report["banner"].as_str().unwrap_or_default();
    assert!(
        banner.starts_with("Microphone changes when voxtype restarts."),
        "{report}"
    );
    // A stopped daemon can be started from the banner.
    assert_eq!(report["restart_button"], true);
    assert!(banner.contains("isn't running"), "{banner}");
}

#[test]
fn search_crosses_sections() {
    let Some(home) = Home::new(54, "engine = \"whisper\"\n") else {
        return;
    };
    let report = home.run(&cli(), &[], "search:microphone", "search");
    let w = widgets(&report);
    assert!(w.contains(&"audio.device".to_string()), "{w:?}");
    assert!(!w.contains(&"whisper.model".to_string()), "{w:?}");
}

#[test]
fn first_run_offers_both_ways_and_can_wait() {
    let Some(home) = Home::new(55, "engine = \"whisper\"\n") else {
        return;
    };
    // No model on disk and no cloud setup: the CLI's `setup first-run`
    // says a choice is needed.
    let report = home.run_raw(&cli(), &[], "", "first-run");
    assert_eq!(report["screen"], "first-run", "{report}");
    let w = widgets(&report);
    for name in ["firstRunDownload", "firstRunCloud", "firstRunLater"] {
        assert!(w.contains(&name.to_string()), "{name}: {w:?}");
    }
    let later = home.run_raw(&cli(), &[], "click:firstRunLater", "first-run-later");
    assert_eq!(later["screen"], "settings", "{later}");
    let cloud = home.run_raw(&cli(), &[], "click:firstRunCloud", "first-run-cloud");
    assert_eq!(cloud["screen"], "settings", "{cloud}");
    assert_eq!(cloud["setup"], "cloud", "{cloud}");
    assert!(widgets(&cloud).contains(&"cloudPendingFlip".to_string()));
    // `--setup cloud` (the notice's Use the cloud) skips the choice.
    let direct = home.run_raw(&cli(), &["--setup", "cloud"], "", "setup-cloud");
    assert_eq!(direct["screen"], "settings");
    assert_eq!(direct["section"], "Cloud");
    assert_eq!(direct["setup"], "cloud");
    assert!(widgets(&direct).contains(&"hostedCloudCard".to_string()));
    // Nothing was written by looking.
    assert_eq!(home.config(), "engine = \"whisper\"\n");
}

#[test]
fn an_old_cli_without_first_run_or_setups_still_works() {
    let Some(home) = Home::new(56, "engine = \"whisper\"\n") else {
        return;
    };
    // A CLI from before 1.4.0: no dictation keys in the schema.
    let shim = home.dir.path().join("voxtype-old");
    std::fs::write(
        &shim,
        format!(
            "#!/bin/sh\ncase \"$*\" in *\"config schema --json\"*) \
             '{}' \"$@\" | python3 -c 'import json,sys; d=json.load(sys.stdin); \
             d[\"keys\"]=[k for k in d[\"keys\"] if not k[\"key\"].startswith(\"dictation.\")]; \
             d.pop(\"cli_features\", None); d.pop(\"profile_keys\", None); \
             print(json.dumps(d))'; exit;; *\"setup first-run\"*) exit 2;; esac\n\
             exec '{}' \"$@\"\n",
            cli().display(),
            cli().display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
    if Command::new("python3").arg("--version").output().is_err() {
        return;
    }
    let report = home.run(&shim, &[], "", "old-cli");
    assert_eq!(report["screen"], "settings", "{report}");
    let sections = report["sections"].as_array().unwrap();
    assert!(
        !sections.contains(&serde_json::json!("Profiles")),
        "{report}"
    );
    let w = widgets(&report);
    assert!(w.contains(&"engine".to_string()), "{w:?}");
    assert!(!w.contains(&"source:cloud".to_string()), "{w:?}");
}

#[test]
fn profiles_are_created_edited_renamed_and_deleted() {
    let config = "engine = \"whisper\"\n[dictation]\nsource = \"local\"\n\
                  local_engine = \"whisper\"\n[profiles.code]\nengine = \"local\"\n";
    let Some(home) = Home::new(57, config) else {
        return;
    };
    let report = home.run(
        &cli(),
        &["--section", "Profiles"],
        "type:newProfileName=meeting;type:profiles.meeting.language=cs;\
         click:profiles.code.streaming:on;select:profiles.code.output_mode=1",
        "profiles",
    );
    assert_eq!(report["errors"], serde_json::json!({}), "{report}");
    let written = home.config();
    assert!(written.contains("[profiles.meeting]"), "{written}");
    assert!(written.contains("language = \"cs\""), "{written}");
    assert!(written.contains("streaming = true"), "{written}");
    assert!(written.contains("output_mode = "), "{written}");
    // A new profile starts on the setup plain dictation is not using; with
    // no cloud engine yet, the CLI warns and the window shows it.
    assert!(written.contains("engine = \"cloud\""), "{written}");
    assert!(
        report["notices"]["profiles.meeting.engine"].is_string(),
        "{report}"
    );
    // The CLI's warning about it is a notice, not an error.
    assert_eq!(report["errors"], serde_json::json!({}), "{report}");
    // Profile fields are read per recording: no restart is owed.
    assert_eq!(report["banner"], serde_json::Value::Null, "{report}");

    let report = home.run(
        &cli(),
        &["--section", "Profiles"],
        "click:renameButton:meeting;type:rename:meeting=calls;click:deleteButton:code;\
         click:deleteConfirm:code",
        "profiles-rename",
    );
    assert_eq!(report["errors"], serde_json::json!({}), "{report}");
    let written = home.config();
    assert!(written.contains("[profiles.calls]"), "{written}");
    assert!(!written.contains("[profiles.meeting]"), "{written}");
    assert!(!written.contains("[profiles.code]"), "{written}");
}

#[test]
fn a_cli_without_profile_editing_shows_profiles_read_only() {
    let config = "engine = \"whisper\"\n[profiles.code]\nengine = \"local\"\n";
    let Some(home) = Home::new(58, config) else {
        return;
    };
    if Command::new("python3").arg("--version").output().is_err() {
        return;
    }
    let shim = home.dir.path().join("voxtype-no-profiles");
    std::fs::write(
        &shim,
        format!(
            "#!/bin/sh\ncase \"$*\" in *\"config schema --json\"*) \
             '{}' \"$@\" | python3 -c 'import json,sys; d=json.load(sys.stdin); \
             d.pop(\"profile_keys\", None); d.pop(\"cli_features\", None); \
             print(json.dumps(d))'; exit;; esac\n\
             exec '{}' \"$@\"\n",
            cli().display(),
            cli().display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
    let report = home.run(&shim, &["--section", "Profiles"], "", "profiles-read-only");
    let w = widgets(&report);
    assert!(w.contains(&"profilesReadOnly".to_string()), "{w:?}");
    assert!(!w.contains(&"newProfileName".to_string()), "{w:?}");
    assert!(!w.contains(&"renameButton:code".to_string()), "{w:?}");
}

/// The real CLI, plus an ElevenLabs cloud engine that takes a key file, as
/// a build with it would report: `info engines`, `keys status` and
/// `keys set` (which saves stdin to the key file).
fn keyed_shim(home: &Home) -> Option<PathBuf> {
    if Command::new("python3").arg("--version").output().is_err() {
        return None;
    }
    let shim = home.dir.path().join("voxtype-keys");
    std::fs::write(
        &shim,
        format!(
            r#"#!/bin/sh
KEY="$XDG_CONFIG_HOME/voxtype/keys/elevenlabs"
case "$*" in
  *"info engines --json"*)
    '{cli}' "$@" | python3 -c 'import json,os,sys
d=json.load(sys.stdin)
have=os.path.exists(sys.argv[1])
d.append({{"name":"elevenlabs","display_name":"ElevenLabs","location":"cloud","compiled":True,
  "model":"scribe_v2","streaming":False,
  "credentials":"key from the key file" if have else "no usable API key: run voxtype keys set elevenlabs"}})
print(json.dumps(d))' "$KEY"; exit;;
  *"keys status --json"*) echo '[{{"id":"elevenlabs","provider":"ElevenLabs","ready":false}}]'; exit 0;;
  *"keys set elevenlabs"*) mkdir -p "$(dirname "$KEY")"; cat > "$KEY"; echo "Saved"; exit 0;;
esac
exec '{cli}' "$@"
"#,
            cli = cli().display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
    Some(shim)
}

#[test]
fn every_cloud_provider_is_a_row_and_a_click_switches() {
    let config = "engine = \"whisper\"\n[dictation]\nsource = \"cloud\"\n\
                  local_engine = \"whisper\"\ncloud_engine = \"soniox\"\n";
    let Some(home) = Home::new(60, config) else {
        return;
    };
    let Some(shim) = keyed_shim(&home) else {
        return;
    };
    let report = home.run(&shim, &["--setup", "cloud"], "", "providers");
    let w = widgets(&report);
    for name in [
        "provider:soniox",
        "provider:elevenlabs",
        "provider:remote",
        "providerFacts:elevenlabs",
        "addKey:elevenlabs",
        "providerCurrent:soniox",
        "providerSettings:remote",
        "hostedCloudCard",
    ] {
        assert!(w.contains(&name.to_string()), "{name}: {w:?}");
    }
    // The current provider's settings sit under its row.
    assert!(w.contains(&"soniox.region".to_string()), "{w:?}");
    // The current provider has no key, so where it goes is already open.
    assert!(w.contains(&"keyHelp:soniox".to_string()), "{w:?}");
    assert!(!w.contains(&"keyHelp:elevenlabs".to_string()), "{w:?}");

    // A click on another row makes it the cloud setup.
    let report = home.run(
        &shim,
        &["--setup", "cloud"],
        "click:provider:remote",
        "switched",
    );
    assert_eq!(report["errors"], serde_json::json!({}), "{report}");
    assert!(
        home.config().contains("cloud_engine = \"remote\""),
        "{}",
        home.config()
    );
    assert!(widgets(&report).contains(&"providerCurrent:remote".to_string()));
}

#[test]
fn assemblyai_language_codes_are_editable_in_cloud_settings() {
    let config = "engine = \"whisper\"\n[dictation]\nsource = \"cloud\"\n\
                  local_engine = \"whisper\"\ncloud_engine = \"assemblyai\"\n";
    let Some(home) = Home::new(63, config) else {
        return;
    };
    let report = home.run(
        &cli(),
        &["--setup", "cloud"],
        "type:assemblyai.language_codes=en, es",
        "assemblyai-languages",
    );
    assert_eq!(report["errors"], serde_json::json!({}), "{report}");
    assert!(widgets(&report).contains(&"assemblyai.language_codes".to_string()));
    let config: toml::Value = toml::from_str(&home.config()).unwrap();
    assert_eq!(
        config["assemblyai"]["language_codes"].as_array().unwrap(),
        &[
            toml::Value::String("en".into()),
            toml::Value::String("es".into())
        ]
    );
}

#[test]
fn add_key_saves_through_keys_set_and_never_shows_the_key() {
    let config = "engine = \"whisper\"\n[dictation]\nsource = \"cloud\"\n\
                  local_engine = \"whisper\"\ncloud_engine = \"soniox\"\n";
    let Some(home) = Home::new(61, config) else {
        return;
    };
    let Some(shim) = keyed_shim(&home) else {
        return;
    };
    let secret = "sk-test-0123456789";
    let report = home.run(
        &shim,
        &["--setup", "cloud"],
        &format!("click:addKey:elevenlabs;type:keyEntry:elevenlabs={secret}"),
        "key-saved",
    );
    assert_eq!(report["errors"], serde_json::json!({}), "{report}");
    let saved =
        std::fs::read_to_string(home.dir.path().join("config/voxtype/keys/elevenlabs")).unwrap();
    // keys set gets the trimmed key and a newline on stdin.
    assert_eq!(saved, format!("{secret}\n"));
    // The key reached the CLI on stdin only, and the window shows none of it.
    assert!(!report.to_string().contains(secret), "{report}");
    let w = widgets(&report);
    assert!(!w.contains(&"addKey:elevenlabs".to_string()), "{w:?}");
    // What keys set said stays under the field.
    assert_eq!(report["notices"]["key:elevenlabs"], "Saved", "{report}");
    assert!(w.contains(&"keyNotice:elevenlabs".to_string()), "{w:?}");
    assert!(!home.config().contains(secret));
}

#[test]
fn a_daemon_that_cannot_dictate_says_why() {
    let config = "engine = \"whisper\"\n[dictation]\nsource = \"cloud\"\n\
                  local_engine = \"whisper\"\ncloud_engine = \"soniox\"\n";
    let Some(home) = Home::new(62, config) else {
        return;
    };
    let shim = home.dir.path().join("voxtype-not-ready");
    std::fs::write(
        &shim,
        format!(
            "#!/bin/sh\ncase \"$*\" in *\"status --format json --extended\"*) \
             echo '{{\"class\":\"idle\",\"dictation\":{{\"source\":\"cloud\",\
             \"engine\":\"soniox\",\"cloud_engine\":\"soniox\",\"fell_back\":false,\
             \"live\":true,\"ready\":false,\"problem\":\"no API key\"}}}}'; \
             exit 0;; esac\nexec '{}' \"$@\"\n",
            cli().display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
    let report = home.run(&shim, &[], "", "not-ready");
    assert_eq!(
        report["header_in_use"], "Not ready (Soniox Cloud: no API key)",
        "{report}"
    );
}
