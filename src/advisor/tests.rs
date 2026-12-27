//! Comprehensive unit tests for the Configuration Advisor (#1012–#1017).

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::json;
use tempfile::tempdir;

use crate::config::{Config, LanguageConfig, OutputDriver, OutputMode, TranscriptionEngine};
use crate::first_run::Hardware;
use crate::settings_view::HealthView;

use super::apply::{apply_suggestion, preview_suggestion, undo_last, AdvisorError, DaemonActivity};
use super::benchmark::{run_benchmark_with, BenchmarkError, BenchmarkOptions, RawMeasurement};
use super::provenance::{collect_effective_settings, CliOverrides, SettingSource};
use super::state::{AdvisorState, BenchmarkRecord};
use super::{
    analyze, format_text_report, AdvisorInput, Category, Confidence, DetectedEnvironment,
    EvidenceItem, SettingChange, Suggestion, SuggestionStatus, VerifiedAcceleration,
    SCHEMA_VERSION,
};

fn healthy_hardware() -> Hardware {
    Hardware {
        parakeet_gguf: true,
        whisper_gpu: true,
        avx2: true,
        avx512: false,
    }
}

fn healthy_detected() -> DetectedEnvironment {
    DetectedEnvironment {
        display_server: "Wayland".into(),
        desktop: Some("Hyprland".into()),
        cpu_avx2: true,
        cpu_avx512: false,
        gpu_nvidia: false,
        gpu_amd: true,
        gpu_intel: false,
        vulkan_runtime_available: true,
        vulkan_blocker: None,
        intel_npu_detected: false,
        hexagon_npu_detected: false,
        hexagon_npu_issue: None,
        total_memory_mb: Some(16_384),
        available_memory_mb: Some(10_000),
        available_drivers: vec!["wtype".into(), "wl-copy".into()],
        installed_drivers: vec!["wtype".into(), "wl-copy".into()],
        probe_failures: Vec::new(),
    }
}

fn verified_gpu() -> VerifiedAcceleration {
    VerifiedAcceleration {
        state: "gpu".into(),
        backend: Some("vulkan".into()),
        device: Some("AMD Radeon RX 7800 XT".into()),
        explanation: "The daemon is running on the GPU.".into(),
        evidence: vec!["daemon: Vulkan0".into()],
    }
}

fn healthy_parakeet_config() -> Config {
    let mut cfg = Config::default();
    cfg.set_model_for(
        TranscriptionEngine::Parakeet,
        crate::model_upgrade::ULTRA_MODEL,
    );
    cfg
}

fn make_input(
    config: Config,
    hardware: Hardware,
    detected: DetectedEnvironment,
    verified_acceleration: VerifiedAcceleration,
) -> AdvisorInput {
    let env_empty = |_: &str| None;
    let effective_settings =
        collect_effective_settings(&config, None, &env_empty, &CliOverrides::default());
    AdvisorInput {
        config,
        config_path: Some(PathBuf::from("/tmp/voxtype-test.toml")),
        effective_settings,
        hardware,
        detected,
        verified_acceleration,
        configured_model_installed: true,
        recommended_model_installed: true,
        legacy_artifacts: Vec::new(),
        deprecated_whisper_quant: false,
        state: AdvisorState::default(),
        now_epoch_secs: 1_750_000_000,
    }
}

// ---------------------------------------------------------------------------
// #1012: Provenance, healthy no-op, evidence, separation, shared surface data
// ---------------------------------------------------------------------------

#[test]
fn provenance_reports_default_config_env_and_cli_sources() {
    let toml_text = r#"
engine = "whisper"
[whisper]
model = "small.en"
[output]
mode = "type"
"#;
    let file_table: toml::Table = toml_text.parse().unwrap();

    let mut cfg = Config {
        engine: TranscriptionEngine::Whisper,
        ..Default::default()
    };
    cfg.whisper.model = "small.en".into();
    cfg.whisper.language = LanguageConfig::Single("de".into());
    cfg.output.mode = OutputMode::Clipboard;

    let mut env_map = HashMap::new();
    env_map.insert("VOXTYPE_LANGUAGE".to_string(), "de".to_string());
    let env_lookup = |var: &str| env_map.get(var).cloned();

    let cli = CliOverrides {
        output_mode: Some("--clipboard".into()),
        ..CliOverrides::default()
    };

    let settings = collect_effective_settings(&cfg, Some(&file_table), &env_lookup, &cli);
    let by_key = |k: &str| settings.iter().find(|s| s.key == k).unwrap();

    assert_eq!(by_key("engine").source, SettingSource::ConfigFile);
    assert_eq!(by_key("whisper.model").source, SettingSource::ConfigFile);
    assert_eq!(by_key("whisper.language").source, SettingSource::Env);
    assert_eq!(
        by_key("whisper.language").source_detail.as_deref(),
        Some("VOXTYPE_LANGUAGE")
    );
    assert_eq!(by_key("output.mode").source, SettingSource::Cli);
    assert_eq!(
        by_key("output.mode").source_detail.as_deref(),
        Some("--clipboard")
    );
    assert_eq!(
        by_key("whisper.gpu_isolation").source,
        SettingSource::Default
    );
}

#[test]
fn healthy_configuration_produces_no_suggestions() {
    let input = make_input(
        healthy_parakeet_config(),
        healthy_hardware(),
        healthy_detected(),
        verified_gpu(),
    );
    let report = analyze(&input, false);
    assert_eq!(report.schema, SCHEMA_VERSION);
    assert!(
        report.healthy,
        "expected healthy, got: {:?}",
        report.suggestions
    );
    assert!(report.suggestions.is_empty());

    let text = format_text_report(&report);
    assert!(text.contains("Configuration looks healthy"));
}

#[test]
fn configured_detected_and_verified_accel_are_reported_separately() {
    let mut cfg = healthy_parakeet_config();
    cfg.parakeet.as_mut().unwrap().gguf_backend = "vulkan".into();

    // Config asks for vulkan and GPU is detected, but daemon isn't running —
    // verified_acceleration must still report not-running, never "gpu".
    let input = make_input(
        cfg,
        healthy_hardware(),
        healthy_detected(),
        VerifiedAcceleration::unknown_not_running(),
    );
    let report = analyze(&input, false);
    assert_eq!(report.configured.gguf_backend.as_deref(), Some("vulkan"));
    assert!(report.detected.has_any_gpu());
    assert_eq!(report.verified_acceleration.state, "not-running");
}

#[test]
fn cli_json_and_settings_view_parse_identical_report() {
    let mut cfg = Config::default(); // old default whisper base.en
    cfg.whisper.model = "base.en".into();
    let input = make_input(cfg, healthy_hardware(), healthy_detected(), verified_gpu());
    let report = analyze(&input, false);
    assert!(!report.healthy);

    let json_val = serde_json::to_value(&report).unwrap();
    let view = HealthView::parse(&json_val).unwrap();
    assert_eq!(view.report, report);
    assert!(view.summary_banner().contains("suggestion"));
}

// ---------------------------------------------------------------------------
// #1013: Output driver, model/language, and acceleration advice
// ---------------------------------------------------------------------------

#[test]
fn kde_wayland_recommends_available_kde_driver_and_flags_missing_prereq() {
    let mut detected = healthy_detected();
    detected.desktop = Some("KDE".into());
    detected.available_drivers = vec!["kwin-type".into(), "wl-copy".into()];
    detected.installed_drivers = vec!["kwin-type".into(), "wl-copy".into()];

    let input = make_input(
        healthy_parakeet_config(),
        healthy_hardware(),
        detected.clone(),
        verified_gpu(),
    );
    let report = analyze(&input, false);
    let s = report.find_suggestion("output.kde-wayland-driver").unwrap();
    assert!(s.applicable);
    assert_eq!(s.changes[0].key, "output.driver_order");
    assert!(s.changes[0].raw_value.starts_with("kwin-type,"));

    // Now without any KDE driver installed: non-applicable with unmet prerequisite.
    detected.available_drivers = vec!["wl-copy".into()];
    detected.installed_drivers = vec!["wl-copy".into()];
    let input_missing = make_input(
        healthy_parakeet_config(),
        healthy_hardware(),
        detected,
        verified_gpu(),
    );
    let report_missing = analyze(&input_missing, false);
    let s_missing = report_missing
        .find_suggestion("output.kde-wayland-driver")
        .unwrap();
    assert!(!s_missing.applicable);
    assert!(s_missing.unavailable_reason.is_some());
    assert!(s_missing.prerequisites.iter().any(|p| !p.met));
}

#[test]
fn wtype_is_supported_on_wayland_and_clipboard_opt_out_is_respected() {
    // Explicit clipboard opt-out on KDE Wayland: no output driver suggestion.
    let mut cfg = healthy_parakeet_config();
    cfg.output.mode = OutputMode::Clipboard;
    let mut detected = healthy_detected();
    detected.desktop = Some("KDE".into());
    detected.available_drivers = vec!["wl-copy".into()];

    let input = make_input(cfg, healthy_hardware(), detected, verified_gpu());
    let report = analyze(&input, false);
    assert!(report
        .find_suggestion("output.kde-wayland-driver")
        .is_none());

    // Non-KDE Wayland with ydotool pinned but unavailable while wtype is ready.
    let mut cfg2 = healthy_parakeet_config();
    cfg2.output.driver_order = Some(vec![OutputDriver::Ydotool, OutputDriver::Clipboard]);
    let input2 = make_input(cfg2, healthy_hardware(), healthy_detected(), verified_gpu());
    let report2 = analyze(&input2, false);
    let s = report2.find_suggestion("output.wayland-wtype").unwrap();
    assert!(s.applicable);
    assert!(s.changes[0].raw_value.starts_with("wtype,"));
}

#[test]
fn legacy_onnx_model_flags_gguf_migration_with_download_prereq() {
    let mut cfg = Config::default();
    cfg.set_model_for(TranscriptionEngine::Parakeet, "parakeet-tdt-0.6b-v3-int8");

    let mut input = make_input(cfg, healthy_hardware(), healthy_detected(), verified_gpu());
    input.recommended_model_installed = false;

    let report = analyze(&input, false);
    let s = report.find_suggestion("model.onnx-to-gguf").unwrap();
    assert!(!s.applicable);
    assert!(s.download_bytes > 0);
    assert!(s.license.is_some());
    assert!(s.restart_required);
    assert!(s
        .prerequisites
        .iter()
        .any(|p| !p.met && p.command.is_some()));

    // Once downloaded, the same suggestion becomes applicable.
    input.recommended_model_installed = true;
    let report_ready = analyze(&input, false);
    let s_ready = report_ready.find_suggestion("model.onnx-to-gguf").unwrap();
    assert!(s_ready.applicable);
    assert_eq!(s_ready.download_bytes, 0);
}

#[test]
fn english_only_model_with_non_english_language_flags_mismatch() {
    let mut cfg = Config {
        engine: TranscriptionEngine::Whisper,
        ..Default::default()
    };
    cfg.whisper.model = "base.en".into();
    cfg.whisper.language = LanguageConfig::Single("fr".into());

    let input = make_input(cfg, healthy_hardware(), healthy_detected(), verified_gpu());
    let report = analyze(&input, false);
    let s = report.find_suggestion("model.language-mismatch").unwrap();
    assert_eq!(s.category, Category::Model);
    assert_eq!(s.confidence, Confidence::High);
    assert!(s.evidence.iter().any(|e| e.detail.contains("fr")));
}

#[test]
fn acceleration_flags_unused_vulkan_cpu_fallback_npu_and_memory_pressure() {
    // 1. Unused Vulkan GPU (pinned cpu)
    let mut cfg = healthy_parakeet_config();
    cfg.parakeet.as_mut().unwrap().gguf_backend = "cpu".into();
    let input = make_input(cfg, healthy_hardware(), healthy_detected(), verified_gpu());
    let report = analyze(&input, false);
    let s = report.find_suggestion("accel.vulkan-unused").unwrap();
    assert!(s.applicable);
    assert_eq!(s.changes[0].key, "parakeet.gguf_backend");
    assert_eq!(s.changes[0].raw_value, "vulkan");

    // 2. Observed CPU fallback + low memory pressure + Hexagon NPU issue
    let mut detected = healthy_detected();
    detected.available_memory_mb = Some(900);
    detected.hexagon_npu_detected = true;
    detected.hexagon_npu_issue = Some("libcdsprpc.so missing".into());
    let fallback = VerifiedAcceleration {
        state: "cpu-fallback".into(),
        backend: Some("vulkan".into()),
        device: None,
        explanation: "The daemon can use a GPU but is running on CPU.".into(),
        evidence: vec!["whisper_backend_init_gpu: no GPU found".into()],
    };
    let input2 = make_input(
        healthy_parakeet_config(),
        healthy_hardware(),
        detected,
        fallback,
    );
    let report2 = analyze(&input2, false);
    assert!(report2.find_suggestion("accel.cpu-fallback").is_some());
    assert!(report2
        .find_suggestion("accel.hexagon-npu-blocked")
        .is_some());
    let mem = report2.find_suggestion("accel.memory-pressure").unwrap();
    assert!(mem.applicable);
    assert_eq!(mem.changes[0].key, "whisper.on_demand_loading");
}

// ---------------------------------------------------------------------------
// #1014: Subprocess isolation vs resident residency & consent-gated benchmark
// ---------------------------------------------------------------------------

#[test]
fn isolation_advice_labels_estimates_without_benchmark_and_measured_with_benchmark() {
    let mut cfg = Config {
        engine: TranscriptionEngine::Whisper,
        ..Default::default()
    };
    cfg.whisper.model = "large-v3-turbo".into();
    cfg.whisper.gpu_isolation = true;

    let mut input = make_input(cfg, healthy_hardware(), healthy_detected(), verified_gpu());
    let report_est = analyze(&input, false);
    let s_est = report_est
        .find_suggestion("isolation.resident-vs-subprocess")
        .unwrap();
    assert!(s_est.is_estimate);
    assert!(s_est.evidence.iter().any(|e| !e.measured));
    assert!(s_est.summary.contains("cold-start") || s_est.summary.contains("reloading"));

    // Now attach a local benchmark measurement.
    input.state.benchmark = Some(BenchmarkRecord {
        recorded_at_epoch_secs: 1_750_000_000,
        engine: "whisper".into(),
        model: "large-v3-turbo".into(),
        resident_ms: 180,
        isolated_ms: 920,
        resident_rss_mb: Some(1800),
        isolated_idle_rss_mb: Some(120),
        sample_duration_ms: 1500,
        notes: "local test".into(),
    });
    let report_meas = analyze(&input, false);
    let s_meas = report_meas
        .find_suggestion("isolation.resident-vs-subprocess")
        .unwrap();
    assert!(!s_meas.is_estimate);
    assert_eq!(s_meas.confidence, Confidence::High);
    assert!(s_meas.evidence.iter().all(|e| e.measured));
    assert!(s_meas.benefit.contains("920 ms"));
    assert!(s_meas.benefit.contains("180 ms"));
}

#[test]
fn benchmark_requires_consent_blocks_cloud_cleans_temp_wav_and_handles_timeout() {
    let dir = tempdir().unwrap();
    let state_path = dir.path().join("advisor.json");
    let cfg = Config::default();

    // 1. Consent required
    let err = run_benchmark_with(
        &cfg,
        &state_path,
        &BenchmarkOptions {
            consent: false,
            timeout: Duration::from_secs(5),
        },
        |_| unreachable!(),
    )
    .unwrap_err();
    assert_eq!(err, BenchmarkError::ConsentRequired);

    // 2. Cloud engine disallowed (never uploads speech)
    let cloud_cfg = Config {
        engine: TranscriptionEngine::Deepgram,
        ..Default::default()
    };
    let err_cloud = run_benchmark_with(
        &cloud_cfg,
        &state_path,
        &BenchmarkOptions {
            consent: true,
            timeout: Duration::from_secs(5),
        },
        |_| unreachable!(),
    )
    .unwrap_err();
    assert!(matches!(
        err_cloud,
        BenchmarkError::RemoteEngineDisallowed(_)
    ));

    // 3. Success cleans up temp WAV and persists measurement, then clear removes it
    let captured_path = std::sync::Arc::new(std::sync::Mutex::new(None::<PathBuf>));
    let cap_clone = captured_path.clone();
    let rec = run_benchmark_with(
        &cfg,
        &state_path,
        &BenchmarkOptions {
            consent: true,
            timeout: Duration::from_secs(5),
        },
        move |wav| {
            assert!(wav.exists());
            *cap_clone.lock().unwrap() = Some(wav.to_path_buf());
            Ok(RawMeasurement {
                resident_ms: 120,
                isolated_ms: 640,
                resident_rss_mb: Some(500),
                isolated_idle_rss_mb: Some(50),
                notes: "synthetic".into(),
            })
        },
    )
    .unwrap();
    assert_eq!(rec.resident_ms, 120);
    let wav_path = captured_path.lock().unwrap().clone().unwrap();
    assert!(!wav_path.exists(), "temp wav must be cleaned up after run");

    let mut loaded = AdvisorState::load(&state_path);
    assert!(loaded.benchmark.is_some());
    assert!(loaded.clear_benchmark());
    loaded.save(&state_path).unwrap();
    assert!(AdvisorState::load(&state_path).benchmark.is_none());

    // 4. Timeout returns TimedOut and cleans up temp WAV
    let err_timeout = run_benchmark_with(
        &cfg,
        &state_path,
        &BenchmarkOptions {
            consent: true,
            timeout: Duration::from_millis(50),
        },
        |_| {
            std::thread::sleep(Duration::from_millis(250));
            Ok(RawMeasurement {
                resident_ms: 1,
                isolated_ms: 2,
                resident_rss_mb: None,
                isolated_idle_rss_mb: None,
                notes: String::new(),
            })
        },
    )
    .unwrap_err();
    assert!(matches!(err_timeout, BenchmarkError::TimedOut(_)));
}

// ---------------------------------------------------------------------------
// #1015: Review, atomic apply, comments preserved, dismiss/snooze, undo, defer
// ---------------------------------------------------------------------------

#[test]
fn apply_preserves_comments_matches_preview_and_undo_survives_restart() {
    let dir = tempdir().unwrap();
    let config_path = dir.path().join("config.toml");
    let state_path = dir.path().join("advisor.json");

    let original = r#"# User's top comment
engine = "parakeet"

[parakeet]
# Keep this comment intact
model = "parakeet-ultra-Q8_0.gguf"
gguf_backend = "cpu"

[text]
disfluency_removal = true # unrelated setting
"#;
    std::fs::write(&config_path, original).unwrap();

    let cfg: Config = toml::from_str(original).unwrap();
    let input = make_input(cfg, healthy_hardware(), healthy_detected(), verified_gpu());
    let report = analyze(&input, false);
    let suggestion = report.find_suggestion("accel.vulkan-unused").unwrap();

    // Preview matches what will be written.
    let preview = preview_suggestion(&config_path, suggestion);
    assert_eq!(preview.changes.len(), 1);
    assert_eq!(preview.changes[0].key, "parakeet.gguf_backend");
    assert_eq!(preview.changes[0].to, json!("vulkan"));

    // Apply while daemon is recording a dictation -> restart must be deferred!
    let outcome = apply_suggestion(
        &config_path,
        &state_path,
        suggestion,
        DaemonActivity::RecordingDictation,
    )
    .unwrap();
    assert!(outcome.restart_deferred);
    assert!(outcome
        .defer_reason
        .as_deref()
        .unwrap()
        .contains("mid-dictation"));
    assert!(outcome.undo_saved);

    // File has updated value and preserved comments + unrelated settings.
    let updated = std::fs::read_to_string(&config_path).unwrap();
    assert!(updated.contains("# User's top comment"));
    assert!(updated.contains("# Keep this comment intact"));
    assert!(updated.contains("disfluency_removal = true # unrelated setting"));
    assert!(updated.contains("gguf_backend = \"vulkan\""));

    // Simulate a fresh process reload: undo_last reads advisor.json from disk
    // and restores the exact original file while deferring during a meeting.
    let undo_out = undo_last(&state_path, DaemonActivity::ActiveMeeting).unwrap();
    assert_eq!(undo_out.suggestion_id, "accel.vulkan-unused");
    assert!(undo_out.restart_deferred);
    assert!(undo_out
        .defer_reason
        .as_deref()
        .unwrap()
        .contains("meeting"));

    let restored = std::fs::read_to_string(&config_path).unwrap();
    assert_eq!(restored, original);

    // Second undo reports NothingToUndo.
    assert!(matches!(
        undo_last(&state_path, DaemonActivity::NotRunning),
        Err(AdvisorError::NothingToUndo)
    ));
}

#[test]
fn apply_atomically_rejects_incompatible_combination_without_mutating_file() {
    let dir = tempdir().unwrap();
    let config_path = dir.path().join("config.toml");
    let state_path = dir.path().join("advisor.json");

    let original = r#"engine = "whisper"
[whisper]
model = "base"
language = "fr"
"#;
    std::fs::write(&config_path, original).unwrap();

    // Construct a bogus suggestion pairing English-only base.en with language = "fr".
    let bad_suggestion = Suggestion {
        id: "test.bad-combo".into(),
        category: Category::Model,
        title: "Bad combo".into(),
        summary: "Test atomic rejection".into(),
        evidence: vec![EvidenceItem {
            source: "test".into(),
            detail: "test".into(),
            measured: true,
        }],
        evidence_fingerprint: "deadbeef".into(),
        benefit: "none".into(),
        downside: "none".into(),
        confidence: Confidence::Low,
        is_estimate: true,
        prerequisites: Vec::new(),
        download_bytes: 0,
        license: None,
        restart_required: true,
        applicable: true,
        unavailable_reason: None,
        changes: vec![SettingChange {
            key: "whisper.model".into(),
            from: json!("base"),
            to: json!("base.en"),
            raw_value: "base.en".into(),
        }],
        status: SuggestionStatus::Open,
    };

    let err = apply_suggestion(
        &config_path,
        &state_path,
        &bad_suggestion,
        DaemonActivity::NotRunning,
    )
    .unwrap_err();
    assert!(matches!(err, AdvisorError::Validation(_)));
    assert_eq!(std::fs::read_to_string(&config_path).unwrap(), original);
}

#[test]
fn dismiss_and_snooze_persist_and_resurface_on_expiry_or_evidence_change() {
    let dir = tempdir().unwrap();
    let state_path = dir.path().join("advisor.json");

    let mut cfg = healthy_parakeet_config();
    cfg.parakeet.as_mut().unwrap().gguf_backend = "cpu".into();
    let mut input = make_input(cfg, healthy_hardware(), healthy_detected(), verified_gpu());

    let r1 = analyze(&input, false);
    let s1 = r1.find_suggestion("accel.vulkan-unused").unwrap().clone();

    // Snooze for 3 days.
    let mut state = AdvisorState::default();
    state.dismiss(
        &s1.id,
        &s1.evidence_fingerprint,
        input.now_epoch_secs,
        Some(3),
    );
    state.save(&state_path).unwrap();

    // Reload from disk: hidden while within snooze window.
    input.state = AdvisorState::load(&state_path);
    let r2 = analyze(&input, false);
    assert!(r2.healthy);
    assert_eq!(r2.dismissed_count, 1);

    // Still visible when include_dismissed = true.
    let r2_all = analyze(&input, true);
    assert!(matches!(
        r2_all
            .find_suggestion("accel.vulkan-unused")
            .unwrap()
            .status,
        SuggestionStatus::Snoozed { .. }
    ));

    // After snooze expires (3 days + 1 second), it resurfaces!
    input.now_epoch_secs += 3 * 86_400 + 1;
    let r3 = analyze(&input, false);
    assert!(!r3.healthy);
    assert!(r3.find_suggestion("accel.vulkan-unused").is_some());

    // Permanent dismissal stays hidden while evidence matches...
    let mut state2 = AdvisorState::default();
    state2.dismiss(&s1.id, &s1.evidence_fingerprint, input.now_epoch_secs, None);
    state2.save(&state_path).unwrap();
    input.state = AdvisorState::load(&state_path);
    input.now_epoch_secs += 365 * 86_400;
    assert!(analyze(&input, false).healthy);

    // ...but resurfaces when evidence changes (e.g. inference.device pinned instead).
    input.config.parakeet.as_mut().unwrap().gguf_backend = "auto".into();
    input.config.inference.device = Some("cpu".into());
    let r4 = analyze(&input, false);
    assert!(!r4.healthy);
    assert!(r4.find_suggestion("accel.vulkan-unused").is_some());
}

#[test]
fn advisor_reports_legacy_1x_artifacts_and_r3_model_mappings() {
    use crate::setup::legacy_cleanup::{ArtifactKind, LegacyArtifact};

    let mut cfg = Config {
        engine: TranscriptionEngine::Moonshine,
        moonshine: Some(crate::config::MoonshineConfig {
            model: "base-ja".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut input = make_input(
        cfg.clone(),
        healthy_hardware(),
        healthy_detected(),
        VerifiedAcceleration::unknown_not_running(),
    );
    input.legacy_artifacts = vec![LegacyArtifact {
        kind: ArtifactKind::LegacyBinary,
        path: PathBuf::from("/usr/lib/voxtype/voxtype-avx2"),
        detail: "stale 1.x binary".into(),
        writable_by_user: false,
        safe_auto_fix: false,
        remediation_command: "sudo rm -f /usr/lib/voxtype/voxtype-avx2".into(),
    }];

    let report = analyze(&input, false);
    let legacy = report
        .find_suggestion("binary.legacy-1x-artifacts")
        .unwrap();
    assert!(!legacy.applicable);
    assert!(legacy
        .unavailable_reason
        .as_deref()
        .unwrap()
        .contains("sudo rm -f"));

    let migration = report.find_suggestion("model.onnx-to-gguf").unwrap();
    assert_eq!(migration.changes[0].raw_value, "gguf");
    assert_eq!(
        migration.changes[1].raw_value,
        "moonshine-base-ja-Q8_0.gguf"
    );

    // Deprecated Whisper quantization also maps through model.onnx-to-gguf -> standard Whisper.
    cfg.engine = TranscriptionEngine::Whisper;
    cfg.whisper.model = "base.en-q4_0".into();
    let input2 = make_input(
        cfg,
        healthy_hardware(),
        healthy_detected(),
        VerifiedAcceleration::unknown_not_running(),
    );
    let report2 = analyze(&input2, false);
    let w_mig = report2.find_suggestion("model.onnx-to-gguf").unwrap();
    assert_eq!(w_mig.changes[0].raw_value, "whisper");
    assert_eq!(w_mig.changes[1].raw_value, "base.en");
}
