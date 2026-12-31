//! Whole-app tests: every page drawn, saved and applied against a config
//! file of the test's own, never the real one.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{backend::TestBackend, Terminal};

use super::app::{busy_reason, decide_apply, restart_needed, App, Apply, Busy, RestartChecks};
use super::config_editor::set_test_config_path;
use super::section::Section;
use crate::config::{schema, Config};

/// The config 1.1.1 wrote on first run, as an upgrading user has it.
const OLD_CONFIG: &str = include_str!("../../tests/fixtures/configure/config-1.1.1.toml");

/// What a user adds to it by hand: an inline table, comments on values,
/// and settings from pages the default leaves out.
const USER_ADDITIONS: &str = r#"
[text]
spoken_punctuation = true # say "period"
replacements = { "vox type" = "voxtype", "hyperland" = "Hyprland" }

[meeting]
enabled = true
my_name = "Pat"
"#;

/// A config file for this test thread; the guard removes it.
fn config_file(source: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, source).unwrap();
    set_test_config_path(Some(path.clone()));
    (dir, path)
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

/// The app with every page opened once, as a user who looked at each.
fn app_with_every_page_open(force_package_mode: bool) -> App {
    let mut app = App::new(force_package_mode);
    for section in Section::ALL {
        app.jump_to_section(*section);
    }
    app.jump_to_section(Section::Basics);
    app
}

/// The whole screen as text, one line per row, trailing spaces cut.
fn screen(app: &App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| super::draw(f, app)).unwrap();
    let buf = terminal.backend().buffer().clone();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn resolved(path: &std::path::Path) -> serde_json::Value {
    let config: Config = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    schema::get_all_json(&config)
}

#[test]
fn every_page_loads_from_an_old_config() {
    let (_dir, _path) = config_file(&format!("{OLD_CONFIG}{USER_ADDITIONS}"));
    let app = app_with_every_page_open(false);
    for section in Section::ALL {
        if *section == Section::Health {
            assert!(app.health.is_some(), "Health didn't load");
            continue;
        }
        let rows = app.section_rows(*section);
        assert!(
            rows.is_some_and(|r| !r.is_empty()),
            "{} didn't load",
            section.label()
        );
    }
}

/// Labels live in the schema, so this page, `voxtype config schema` and the
/// settings panel use the same words.
#[test]
fn every_keyed_row_is_a_schema_key_under_its_schema_label() {
    let (_dir, _path) = config_file(USER_ADDITIONS);
    let mut app = app_with_every_page_open(false);
    let mut seen = 0;
    let mut check = |app: &App, section: Section| {
        for row in app.section_rows(section).unwrap_or_default() {
            let Some(key) = row.key else { continue };
            let spec = schema::CONFIG_KEYS
                .iter()
                .find(|s| s.key == key)
                .unwrap_or_else(|| panic!("{key} on {} isn't in the schema", section.label()));
            assert_eq!(row.label, spec.label, "{key}");
            seen += 1;
        }
    };
    for section in Section::ALL {
        check(&app, *section);
    }
    // The Engine page shows one active 2.0 engine's rows at a time.
    for engine in [
        "whisper",
        "parakeet",
        "cohere",
        "gguf",
        "tinyasr",
        "deepgram",
        "xai",
        "assemblyai",
        "elevenlabs",
    ] {
        app.engine.as_mut().unwrap().engine = engine.to_string();
        check(&app, Section::Engine);
    }
    assert!(seen > 140, "only {seen} keyed rows");
}

/// Hand-built pages key every setting row, so Basics and the schema can
/// find them. Only problem rows, interactive actions, UI-only info/filter
/// rows, replacements and headings go without.
#[test]
fn hand_built_pages_key_every_setting_row() {
    let (_dir, _path) = config_file(USER_ADDITIONS);
    let app = app_with_every_page_open(false);
    for section in [
        Section::Engine,
        Section::Hotkey,
        Section::Audio,
        Section::Vad,
        Section::Output,
        Section::Notifications,
        Section::Osd,
        Section::Waybar,
        Section::Advanced,
    ] {
        for row in app.section_rows(section).unwrap() {
            assert!(
                row.key.is_some() || row.heading || row.is_action || row.ui_only,
                "{} on {} has no config key",
                row.label,
                section.label()
            );
        }
    }
}

/// Opening every page and saving with nothing changed leaves the file as
/// it was, byte for byte.
#[test]
fn an_old_config_round_trips_unchanged() {
    let source = format!("{OLD_CONFIG}{USER_ADDITIONS}");
    let (_dir, path) = config_file(&source);
    let mut app = app_with_every_page_open(false);
    assert_eq!(app.unsaved_count(), 0);
    let (failed, followups) = app.save_all();
    assert!(failed.is_empty() && followups.is_empty());
    app.apply_saved();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
}

/// A change on Basics saves that setting and nothing else: every other
/// setting reads back the same, and the user's comments and inline
/// tables stay.
#[test]
fn one_change_saves_only_that_setting() {
    let source = format!("{OLD_CONFIG}{USER_ADDITIONS}");
    let (_dir, path) = config_file(&source);
    let before = resolved(&path);
    let mut app = app_with_every_page_open(false);

    // Hotkey mode is the fourth row on Basics.
    app.basics_cursor = 3;
    super::handle_key(&mut app, key(KeyCode::Right));
    assert_eq!(app.unsaved_count(), 1);
    let text = screen(&app, 80, 24);
    assert!(text.contains("● 1 unsaved change"), "{text}");

    let (failed, _) = app.save_all();
    assert!(failed.is_empty());
    app.apply_saved();
    assert_eq!(app.unsaved_count(), 0);

    let after = resolved(&path);
    let changed: Vec<&String> = before
        .as_object()
        .unwrap()
        .keys()
        .filter(|k| before[*k] != after[*k])
        .collect();
    assert_eq!(changed, ["hotkey.mode"]);
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.starts_with("# Voxtype Configuration"));
    assert!(saved.contains("spoken_punctuation = true # say \"period\""));
    assert!(saved.contains("replacements = { \"vox type\" = \"voxtype\""));
}

/// `-c` pointing at a file the service doesn't read: `s` only saves.
#[test]
fn saving_another_config_file_only_saves() {
    let (_dir, path) = config_file(USER_ADDITIONS);
    let mut app = app_with_every_page_open(false);
    app.jump_to_section(Section::Waybar);
    super::handle_key(&mut app, key(KeyCode::Right));
    assert_eq!(app.unsaved_count(), 1);
    let (failed, _) = app.save_all();
    assert!(failed.is_empty());
    app.apply_saved();
    let (_, notice) = app.notice.clone().unwrap();
    assert!(notice.starts_with("Saved to "), "{notice}");
    assert!(!std::fs::read_to_string(&path).unwrap().is_empty());
}

#[test]
fn a_busy_voxtype_is_never_restarted() {
    let busy = |b| RestartChecks {
        selection: None,
        busy: Some(b),
    };
    // Mid-dictation and mid-meeting: saved, not restarted.
    assert_eq!(
        decide_apply(true, true, true, busy(Busy::Dictation)),
        Apply::Busy(Busy::Dictation)
    );
    assert_eq!(
        decide_apply(true, true, true, busy(Busy::Meeting)),
        Apply::Busy(Busy::Meeting)
    );
    // Busy wins over a selection that can't run: either way, no restart.
    let both = RestartChecks {
        selection: Some("model missing".into()),
        busy: Some(Busy::Meeting),
    };
    assert_eq!(
        decide_apply(true, true, true, both),
        Apply::Busy(Busy::Meeting)
    );
    // Idle with a runnable selection: restart.
    assert_eq!(
        decide_apply(true, true, true, RestartChecks::default()),
        Apply::Restart
    );
}

#[test]
fn restarts_only_a_running_voxtype_that_reads_this_file() {
    let idle = RestartChecks::default;
    // Another file: only save, even while voxtype runs.
    assert_eq!(decide_apply(false, true, true, idle()), Apply::OtherFile);
    // A stopped voxtype stays stopped.
    assert_eq!(decide_apply(true, false, true, idle()), Apply::NotRunning);
    // Nothing that needs a restart changed.
    assert_eq!(decide_apply(true, true, false, idle()), Apply::Live);
    // A saved selection that can't run isn't restarted into.
    let invalid = RestartChecks {
        selection: Some("model missing".into()),
        busy: None,
    };
    assert_eq!(
        decide_apply(true, true, true, invalid),
        Apply::Invalid("model missing".into())
    );
}

#[test]
fn busy_is_read_from_the_state_and_meeting_files() {
    use std::io::{Error, ErrorKind};
    let no_meeting = || Err(Error::from(ErrorKind::NotFound));
    let meeting = |s: &str| Ok(s.to_string());
    assert_eq!(busy_reason(Some("idle\n"), no_meeting()), None);
    assert_eq!(busy_reason(Some("idle"), meeting("stopped\n")), None);
    assert_eq!(busy_reason(Some("idle"), meeting("idle")), None);
    for state in ["recording", "transcribing", "outputting", "streaming"] {
        assert_eq!(
            busy_reason(Some(state), no_meeting()),
            Some(Busy::Dictation),
            "{state}"
        );
    }
    assert_eq!(
        busy_reason(Some("idle"), meeting("recording\n")),
        Some(Busy::Meeting)
    );
    assert_eq!(
        busy_reason(Some("idle"), meeting("paused")),
        Some(Busy::Meeting)
    );
    // An unreadable meeting file isn't proof there's no meeting.
    assert_eq!(
        busy_reason(Some("idle"), Err(Error::from(ErrorKind::PermissionDenied))),
        Some(Busy::Meeting)
    );
    // With the state file off, idle can't be told from busy.
    assert_eq!(busy_reason(None, no_meeting()), Some(Busy::Unknown));
}

#[test]
fn only_live_changes_skip_the_restart() {
    let parse = |s: &str| toml::from_str::<Config>(s).unwrap();
    let base = parse("");
    // Nothing changed.
    assert!(!restart_needed(Some(&base), Some(&parse(""))));
    // Waybar's icon theme is read as voxtype runs.
    let theme = parse("[status]\nicon_theme = \"nerd-font\"\n");
    assert!(!restart_needed(Some(&base), Some(&theme)));
    // The hotkey is read at startup.
    let hotkey = parse("[hotkey]\nkey = \"F9\"\n");
    assert!(restart_needed(Some(&base), Some(&hotkey)));
    // A live change with one that isn't still restarts.
    let both = parse("[status]\nicon_theme = \"nerd-font\"\n[hotkey]\nkey = \"F9\"\n");
    assert!(restart_needed(Some(&base), Some(&both)));
    // A file that doesn't parse can't be judged: restart.
    assert!(restart_needed(Some(&base), None));
}

/// The Status page's icon theme is live: saving it applies without a
/// restart, while voxtype keeps running.
#[test]
fn a_live_setting_saves_without_asking_for_a_restart() {
    let (_dir, _path) = config_file("");
    let mut app = app_with_every_page_open(false);
    app.jump_to_section(Section::Waybar);
    // Down to Icon theme, then change it.
    super::handle_key(&mut app, key(KeyCode::Down));
    super::handle_key(&mut app, key(KeyCode::Right));
    assert_eq!(app.unsaved_count(), 1);
    app.save_all();
    assert!(!app.restart_pending, "a live setting needs no restart");
}

/// Every page fits 80x24 without a cut-off pane.
#[test]
fn every_page_fits_80x24() {
    let (_dir, _path) = config_file(&format!("{OLD_CONFIG}{USER_ADDITIONS}"));
    let mut app = app_with_every_page_open(true);
    for section in Section::ALL {
        app.jump_to_section(*section);
        let text = screen(&app, 80, 24);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 24);
        assert!(
            text.contains(&format!("╭ {} ", section.label())),
            "{} pane missing:\n{text}",
            section.label()
        );
        // The pane closes above the status line and footer.
        assert!(lines[21].contains('╰'), "{}:\n{text}", section.label());
    }
}

/// Writes an 80x24 capture of every page to `$VOXTYPE_TUI_CAPTURES`, for
/// review and the pull request. Run it on its own, with HOME and the XDG
/// directories pointed somewhere empty so nothing personal is drawn:
///
/// ```text
/// VOXTYPE_TUI_CAPTURES=/tmp/captures cargo test --lib \
///     tui::screen_tests::capture_every_page -- --ignored
/// ```
#[test]
#[ignore = "writes captures for review"]
fn capture_every_page() {
    let out =
        PathBuf::from(std::env::var("VOXTYPE_TUI_CAPTURES").expect("set VOXTYPE_TUI_CAPTURES"));
    std::fs::create_dir_all(&out).unwrap();
    // The default path, so the status line reads as a user's would. Only
    // ever run with HOME and XDG_CONFIG_HOME pointed somewhere empty.
    let path = Config::default_path().unwrap();
    assert!(
        !path.exists(),
        "{} exists: point HOME and XDG_CONFIG_HOME somewhere empty",
        path.display()
    );
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, format!("{OLD_CONFIG}{USER_ADDITIONS}")).unwrap();
    let mut app = app_with_every_page_open(true);
    for (i, section) in Section::ALL.iter().enumerate() {
        app.jump_to_section(*section);
        let name = format!(
            "{:02}-{}.txt",
            i + 1,
            section.label().to_lowercase().replace(' ', "-")
        );
        std::fs::write(out.join(name), screen(&app, 80, 24) + "\n").unwrap();
    }
    // Basics with a change waiting, and the list focused.
    app.jump_to_section(Section::Basics);
    app.basics_cursor = 3;
    super::handle_key(&mut app, key(KeyCode::Right));
    std::fs::write(
        out.join("15-basics-unsaved.txt"),
        screen(&app, 80, 24) + "\n",
    )
    .unwrap();
}

/// A current GGUF setup (Nemotron on the Parakeet architecture, Vulkan).
const GGUF_CONFIG: &str = r#"engine = "gguf"

[gguf]
model = "nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf"
architecture = "parakeet"
gguf_backend = "vulkan"
"#;

/// The app as a voxtype 2.0 single binary sees `GGUF_CONFIG`.
fn gguf_app(gguf: bool) -> App {
    let mut app = App::new(true);
    let mut inventory = app.inventory.clone();
    inventory.compiled_features.retain(|f| *f != "gguf");
    if gguf {
        inventory.compiled_features.push("gguf");
    }
    app.engine
        .as_mut()
        .unwrap()
        .refresh_binary_match_with_inventory(&inventory);
    app.inventory = inventory;
    app
}

fn basics_rows(app: &App) -> Vec<(String, String, bool)> {
    app.section_rows(Section::Basics)
        .unwrap()
        .into_iter()
        .map(|r| (r.label, r.value, r.attention))
        .collect()
}

/// Basics names the VoxASR local backend and active GGUF model, and a
/// healthy 2.0 setup shows no problem row at all.
#[test]
fn basics_shows_a_gguf_setup_as_it_is() {
    let (_dir, _path) = config_file(GGUF_CONFIG);
    let app = gguf_app(true);
    let rows = basics_rows(&app);
    assert_eq!(rows[0].0, "Dictation");
    assert!(rows[0].1.contains("Local (VoxASR)"), "{}", rows[0].1);
    assert_eq!(rows[1].0, "Model");
    assert_eq!(rows[1].1, "nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf");
    assert_eq!(
        rows.len(),
        6,
        "a healthy setup has no problem rows: {rows:?}"
    );
    assert!(rows.iter().all(|(_, _, attention)| !attention));
    let text = screen(&app, 80, 24);
    assert!(!text.contains("Can't run"), "{text}");
    assert!(!text.contains("can't run"), "{text}");
    assert!(!text.contains('!'), "{text}");
}

/// Basics surfaces R2 leftover 1.x artifacts and R3 1.x model migrations cleanly
/// without any 1.x FixBuild / variant-switch rows.
#[test]
fn basics_surfaces_legacy_1x_artifacts_and_model_migration() {
    let legacy_cfg = "engine = \"moonshine\"\n[moonshine]\nmodel = \"base\"\n";
    let (_dir, _path) = config_file(legacy_cfg);
    let mut app = App::new(false);
    app.legacy_report = crate::setup::legacy_cleanup::LegacyReport {
        artifacts: vec![crate::setup::legacy_cleanup::LegacyArtifact {
            kind: crate::setup::legacy_cleanup::ArtifactKind::LegacyBinary,
            path: std::path::PathBuf::from("/usr/lib/voxtype/voxtype-avx2"),
            detail: "Stale 1.x binary/script: /usr/lib/voxtype/voxtype-avx2".into(),
            writable_by_user: false,
            safe_auto_fix: false,
            remediation_command: "sudo rm -f /usr/lib/voxtype/voxtype-avx2".into(),
            owned_by_package: None,
        }],
    };
    let rows = basics_rows(&app);
    assert!(
        rows.iter()
            .any(|(label, _, attention)| label == "1.x cleanup" && *attention),
        "{rows:?}"
    );
    assert!(
        rows.iter()
            .any(|(label, _, attention)| label == "Model migration" && *attention),
        "{rows:?}"
    );
    assert!(!rows.iter().any(|(label, _, _)| label == "Build"));
}

/// Guided Voice Calibration and Health Advisor are reachable from Audio, Health,
/// and Build pages.
#[test]
fn calibration_and_health_navigation_work() {
    let (_dir, _path) = config_file(GGUF_CONFIG);
    let mut app = app_with_every_page_open(false);

    // Audio page exposes Voice calibration action row and 'c' shortcut
    app.jump_to_section(Section::Audio);
    let audio_rows = app.section_rows(Section::Audio).unwrap();
    let cal_idx = audio_rows
        .iter()
        .position(|r| r.label == "Voice calibration" && r.is_action)
        .expect("Voice calibration row missing on Audio");
    while !app.audio.as_ref().unwrap().on_calibrate {
        super::handle_key(&mut app, key(KeyCode::Down));
    }
    assert_eq!(cal_idx, audio_rows.len() - 1);
    assert_eq!(
        super::handle_key(&mut app, key(KeyCode::Enter)),
        super::app::Action::RunCalibrate
    );
    assert_eq!(
        super::handle_key(&mut app, key(KeyCode::Char('c'))),
        super::app::Action::RunCalibrate
    );

    // Health page supports 'c' for Guided Voice Calibration
    app.jump_to_section(Section::Health);
    assert_eq!(
        super::handle_key(&mut app, key(KeyCode::Char('c'))),
        super::app::Action::RunCalibrate
    );

    // Build page Config advisor row jumps to Health
    app.jump_to_section(Section::Build);
    let advisor_idx = super::build::Row::ALL
        .iter()
        .position(|r| *r == super::build::Row::HealthAdvisor)
        .unwrap();
    app.build_cursor = advisor_idx;
    assert_eq!(
        super::handle_key(&mut app, key(KeyCode::Enter)),
        super::app::Action::None
    );
    assert_eq!(app.current_section, Section::Health);
}

/// Regression guard: TUI source modules contain no stale 1.x worker, OpenVINO,
/// ONNX flake, or variant-switching copy.
#[test]
fn tui_sources_have_no_stale_1x_copy() {
    let tui_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tui");
    let forbidden = [
        "voxtype-gguf-worker",
        "programs.voxtype.package",
        "See the Build page",
        "--features parakeet",
        "setup variant",
        "openvino-intel-npu-plugin",
        "SwitchToVariant",
        "FixBuild",
    ];
    for entry in std::fs::read_dir(&tui_dir).unwrap().flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("rs") {
            continue;
        }
        // screen_tests.rs itself names the forbidden literals in this test.
        if path.file_name().and_then(|s| s.to_str()) == Some("screen_tests.rs") {
            continue;
        }
        let content = std::fs::read_to_string(&path).unwrap();
        for needle in forbidden {
            assert!(
                !content.contains(needle),
                "{} still contains stale 1.x reference {:?}",
                path.display(),
                needle
            );
        }
    }
}

/// Writes an 80x24 capture of Basics on `GGUF_CONFIG` to
/// `$VOXTYPE_TUI_CAPTURES`, as a GGUF-capable build shows it. Run like
/// `capture_every_page`.
#[test]
#[ignore = "writes captures for review"]
fn capture_basics_with_gguf() {
    let out =
        PathBuf::from(std::env::var("VOXTYPE_TUI_CAPTURES").expect("set VOXTYPE_TUI_CAPTURES"));
    std::fs::create_dir_all(&out).unwrap();
    let (_dir, _path) = config_file(GGUF_CONFIG);
    let app = gguf_app(true);
    std::fs::write(out.join("16-basics-gguf.txt"), screen(&app, 80, 24) + "\n").unwrap();
}
