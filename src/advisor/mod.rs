//! Configuration Advisor (#1012–#1017).
//!
//! Inspects effective settings (with provenance), detected hardware/session
//! environment, and verified runtime acceleration — strictly separated so a
//! config file setting is never mistaken for active hardware acceleration —
//! and produces concrete, actionable suggestions for output drivers, models,
//! acceleration, and model residency vs subprocess isolation.
//!
//! Every surface (CLI `voxtype advise`, TUI `Health` page, and GTK4/Omarchy
//! settings health view) consumes the same [`AdvisorReport`] data structure.
//! Inspecting never mutates config, downloads models, or records audio.

pub mod apply;
pub mod benchmark;
pub mod provenance;
pub mod rules;
pub mod state;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::config::{Config, EngineLocation, OutputMode, TranscriptionEngine};
use crate::first_run::Hardware;
use crate::setup::accel::{self, AccelState};
use crate::setup::binary;
use crate::setup::npu;
use crate::setup::vulkan_check;
use crate::setup::{self, DisplayServer};

pub use apply::{
    apply_suggestion, preview_suggestion, undo_last, AdvisorError, ApplyOutcome, ApplyPreview,
    DaemonActivity, UndoOutcome,
};
pub use benchmark::{
    run_benchmark_with, run_local_benchmark, BenchmarkError, BenchmarkOptions, RawMeasurement,
    TempAudioGuard,
};
pub use provenance::{collect_effective_settings, CliOverrides, EffectiveSetting, SettingSource};
pub use state::{
    default_state_path, now_epoch_secs, AdvisorState, BenchmarkRecord, DismissedEntry,
    UndoSnapshot, UndoSummary,
};

/// Schema version of the JSON output emitted by `voxtype advise --json`.
pub const SCHEMA_VERSION: u32 = 1;

/// High-level category of a configuration suggestion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Output,
    Model,
    Acceleration,
    Isolation,
}

impl Category {
    pub const fn label(self) -> &'static str {
        match self {
            Category::Output => "Output driver",
            Category::Model => "Model & language",
            Category::Acceleration => "Acceleration",
            Category::Isolation => "Isolation & residency",
        }
    }
}

/// Confidence in a suggestion based on how directly the evidence supports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    Low,
    Medium,
    High,
}

impl Confidence {
    pub const fn label(self) -> &'static str {
        match self {
            Confidence::High => "high",
            Confidence::Medium => "medium",
            Confidence::Low => "low",
        }
    }
}

/// One piece of evidence supporting a suggestion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceItem {
    /// Where the fact came from (e.g. `"config"`, `"detected_hardware"`,
    /// `"verified_accel"`, `"local_benchmark"`, `"estimate"`).
    pub source: String,
    pub detail: String,
    /// `true` when observed or measured on this host; `false` for heuristic
    /// estimates.
    pub measured: bool,
}

/// A requirement that must be satisfied before or alongside applying a
/// suggestion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prerequisite {
    /// Category such as `"dependency"`, `"model_download"`, `"hardware"`, or
    /// `"restart"`.
    pub kind: String,
    pub description: String,
    pub met: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

/// One exact config key mutation proposed by a suggestion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingChange {
    /// Dotted schema key (e.g. `"engine"`, `"parakeet.model"`, `"output.driver_order"`).
    pub key: String,
    /// Current effective value before applying.
    pub from: Json,
    /// Proposed value after applying.
    pub to: Json,
    /// String form passed to schema validation (`schema::validate_value`).
    pub raw_value: String,
}

/// Visibility state of a suggestion with respect to user dismissals/snoozes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SuggestionStatus {
    Open,
    Dismissed,
    Snoozed { until_epoch_secs: u64 },
}

/// A concrete, actionable configuration improvement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Suggestion {
    pub id: String,
    pub category: Category,
    pub title: String,
    pub summary: String,
    pub evidence: Vec<EvidenceItem>,
    /// Deterministic fingerprint over `evidence`, so a dismissed suggestion
    /// stays hidden until its snooze expires or the evidence changes.
    pub evidence_fingerprint: String,
    pub benefit: String,
    pub downside: String,
    pub confidence: Confidence,
    /// `true` when expected gains/costs are estimates rather than local
    /// measurements.
    pub is_estimate: bool,
    pub prerequisites: Vec<Prerequisite>,
    /// Bytes that would need to be downloaded (0 when already on disk or none).
    pub download_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    pub restart_required: bool,
    /// Whether `voxtype advise apply <id>` can apply this suggestion directly
    /// on this host right now.
    pub applicable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
    pub changes: Vec<SettingChange>,
    pub status: SuggestionStatus,
}

/// Summary of what the user's configuration asks for (intent, never claimed
/// as verified active hardware).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfiguredSummary {
    pub engine: String,
    pub model: String,
    pub language: String,
    pub output_mode: String,
    pub driver_order: Option<Vec<String>>,
    pub gpu_isolation: bool,
    pub on_demand_loading: bool,
    pub gguf_backend: Option<String>,
    pub inference_device: Option<String>,
    pub gpu_release: Option<String>,
    pub is_cloud: bool,
}

impl ConfiguredSummary {
    pub fn from_config(config: &Config) -> Self {
        let gguf_backend = provenance::active_gguf_backend_setting(config).map(|(_, v)| v);
        Self {
            engine: config.engine.name().to_string(),
            model: config.model_name().to_string(),
            language: config
                .active_language()
                .or_else(|| config.text.declared_language())
                .unwrap_or("auto")
                .to_string(),
            output_mode: format!("{:?}", config.output.mode).to_ascii_lowercase(),
            driver_order: config
                .output
                .driver_order
                .as_ref()
                .map(|list| list.iter().map(|d| d.to_string()).collect()),
            gpu_isolation: config.whisper.gpu_isolation,
            on_demand_loading: config.whisper.on_demand_loading,
            gguf_backend,
            inference_device: config.inference.device.clone(),
            gpu_release: config
                .inference
                .gpu_release
                .map(|r| format!("{r:?}").to_ascii_lowercase()),
            is_cloud: config.engine.info().location == EngineLocation::Cloud,
        }
    }
}

/// Detected host hardware and desktop session (observed without mutating
/// anything).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedEnvironment {
    pub display_server: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop: Option<String>,
    pub cpu_avx2: bool,
    pub cpu_avx512: bool,
    pub gpu_nvidia: bool,
    pub gpu_amd: bool,
    pub gpu_intel: bool,
    pub vulkan_runtime_available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vulkan_blocker: Option<String>,
    pub intel_npu_detected: bool,
    pub hexagon_npu_detected: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hexagon_npu_issue: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_memory_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_memory_mb: Option<u64>,
    pub available_drivers: Vec<String>,
    pub installed_drivers: Vec<String>,
    /// Probes that failed or could not complete; surfaced instead of hidden.
    #[serde(default)]
    pub probe_failures: Vec<String>,
}

impl DetectedEnvironment {
    pub fn has_any_gpu(&self) -> bool {
        self.gpu_nvidia || self.gpu_amd || self.gpu_intel
    }

    pub fn is_kde_wayland(&self) -> bool {
        self.display_server.eq_ignore_ascii_case("wayland")
            && self
                .desktop
                .as_deref()
                .is_some_and(|d| d.to_ascii_lowercase().contains("kde"))
    }

    pub fn is_wayland(&self) -> bool {
        self.display_server.eq_ignore_ascii_case("wayland")
    }

    pub fn has_available_driver(&self, name: &str) -> bool {
        self.available_drivers
            .iter()
            .any(|d| d.eq_ignore_ascii_case(name))
    }

    pub fn has_installed_driver(&self, name: &str) -> bool {
        self.installed_drivers
            .iter()
            .any(|d| d.eq_ignore_ascii_case(name))
    }
}

/// Verified runtime acceleration from [`crate::setup::accel::report`].
/// Strictly separated from [`ConfiguredSummary`] and [`DetectedEnvironment`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedAcceleration {
    /// One of `"gpu"`, `"cpu-fallback"`, `"cpu-only"`, `"unknown"`,
    /// `"not-running"`.
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    pub explanation: String,
    pub evidence: Vec<String>,
}

impl VerifiedAcceleration {
    pub fn from_report(report: &accel::AccelReport) -> Self {
        Self {
            state: report.state.tag().to_string(),
            backend: report.backend.map(str::to_string),
            device: report.device.clone(),
            explanation: report.explanation().to_string(),
            evidence: report.evidence.clone(),
        }
    }

    pub fn unknown_not_running() -> Self {
        Self {
            state: AccelState::NotRunning.tag().to_string(),
            backend: None,
            device: None,
            explanation: AccelState::NotRunning.explanation().to_string(),
            evidence: Vec::new(),
        }
    }
}

/// All inputs required to run the pure advisor rules without I/O.
#[derive(Debug, Clone)]
pub struct AdvisorInput {
    pub config: Config,
    pub config_path: Option<PathBuf>,
    pub effective_settings: Vec<EffectiveSetting>,
    pub hardware: Hardware,
    pub detected: DetectedEnvironment,
    pub verified_acceleration: VerifiedAcceleration,
    pub configured_model_installed: bool,
    pub recommended_model_installed: bool,
    pub legacy_artifacts: Vec<crate::setup::legacy_cleanup::LegacyArtifact>,
    pub deprecated_whisper_quant: bool,
    pub state: AdvisorState,
    pub now_epoch_secs: u64,
}

/// Complete report produced by [`analyze`] and serialized by
/// `voxtype advise --json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AdvisorReport {
    pub schema: u32,
    /// `true` when there are no open (non-dismissed, non-snoozed) suggestions.
    pub healthy: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_path: Option<String>,
    pub effective_settings: Vec<EffectiveSetting>,
    pub configured: ConfiguredSummary,
    pub detected: DetectedEnvironment,
    pub verified_acceleration: VerifiedAcceleration,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub benchmark: Option<BenchmarkRecord>,
    /// Active (open) suggestions, or all suggestions when `include_dismissed`
    /// was requested.
    pub suggestions: Vec<Suggestion>,
    /// Count of suggestions currently hidden by dismiss or snooze.
    pub dismissed_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo_available: Option<UndoSummary>,
}

impl AdvisorReport {
    pub fn find_suggestion(&self, id: &str) -> Option<&Suggestion> {
        self.suggestions.iter().find(|s| s.id == id)
    }
}

/// Read `/proc/meminfo` for total and available RAM in MiB.
fn read_memory_mb() -> (Option<u64>, Option<u64>) {
    let Ok(text) = std::fs::read_to_string("/proc/meminfo") else {
        return (None, None);
    };
    let mut total_kb = None;
    let mut avail_kb = None;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = rest.split_whitespace().next().and_then(|v| v.parse().ok());
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kb = rest.split_whitespace().next().and_then(|v| v.parse().ok());
        }
    }
    (
        total_kb.map(|k: u64| k / 1024),
        avail_kb.map(|k: u64| k / 1024),
    )
}

/// Gather live host observations without mutating config, downloading models,
/// or recording audio.
pub fn gather_input(
    config: &Config,
    config_path: Option<&Path>,
    cli_overrides: &CliOverrides,
    state_path: &Path,
) -> AdvisorInput {
    let file_table = config_path
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|text| text.parse::<toml::Table>().ok());
    let env_lookup = |var: &str| std::env::var(var).ok();
    let effective_settings =
        collect_effective_settings(config, file_table.as_ref(), &env_lookup, cli_overrides);

    let hardware = Hardware::detect();
    let gpus = binary::detect_gpus();
    let display_server = setup::detect_display_server();
    let desktop = std::env::var("XDG_CURRENT_DESKTOP")
        .ok()
        .filter(|s| !s.trim().is_empty());

    let vulkan_facts = vulkan_check::detect(hardware.avx2);
    let vulkan_blocker = vulkan_check::blocker(&vulkan_facts).map(|b| b.summary());
    let vulkan_runtime_available = vulkan_blocker.is_none();

    let mut probe_failures = Vec::new();
    let chain = setup::detect_output_chain_quick();
    let tools = [
        &chain.kwin_type,
        &chain.kwtype,
        &chain.portal,
        &chain.wtype,
        &chain.eitype,
        &chain.dotool,
        &chain.ydotool,
        &chain.xdotool,
        &chain.fcitx5,
        &chain.wl_copy,
        &chain.xclip,
    ];
    let mut available_drivers = Vec::new();
    let mut installed_drivers = Vec::new();
    for tool in tools {
        if tool.installed {
            installed_drivers.push(tool.name.to_string());
        }
        if tool.available {
            available_drivers.push(tool.name.to_string());
        }
    }
    if display_server == DisplayServer::Unknown {
        probe_failures.push(
            "Display server could not be detected (neither WAYLAND_DISPLAY nor DISPLAY is set)"
                .to_string(),
        );
    }

    let intel_npu_detected = Path::new("/dev/accel/accel0").exists();
    let hex = npu::probe_hexagon_npu();
    let hexagon_npu_issue = if hex.detected {
        hex.issues().into_iter().next().map(|(msg, _)| msg)
    } else {
        None
    };

    let (total_memory_mb, available_memory_mb) = read_memory_mb();
    let detected = DetectedEnvironment {
        display_server: display_server.to_string(),
        desktop,
        cpu_avx2: hardware.avx2,
        cpu_avx512: hardware.avx512,
        gpu_nvidia: gpus.nvidia,
        gpu_amd: gpus.amd,
        gpu_intel: gpus.intel,
        vulkan_runtime_available,
        vulkan_blocker,
        intel_npu_detected,
        hexagon_npu_detected: hex.detected,
        hexagon_npu_issue,
        total_memory_mb,
        available_memory_mb,
        available_drivers,
        installed_drivers,
        probe_failures,
    };

    let accel_report = accel::report(config);
    let verified_acceleration = VerifiedAcceleration::from_report(&accel_report);

    let configured_model_installed = crate::first_run::local_model_ready(config);
    let recommended = crate::first_run::recommend_for(
        hardware,
        config
            .active_language()
            .or_else(|| config.text.declared_language()),
    );
    let recommended_model_installed =
        is_model_installed_for(&recommended.engine, &recommended.model);
    let legacy_artifacts =
        crate::setup::legacy_cleanup::inspect(&crate::setup::legacy_cleanup::SystemPaths::live())
            .artifacts;
    let deprecated_whisper_quant = config.engine == TranscriptionEngine::Whisper
        && crate::model_upgrade::is_deprecated_whisper_quant(
            &crate::config::Config::models_dir(),
            config.model_name(),
        );

    let state = AdvisorState::load(state_path);

    AdvisorInput {
        config: config.clone(),
        config_path: config_path.map(Path::to_path_buf),
        effective_settings,
        hardware,
        detected,
        verified_acceleration,
        configured_model_installed,
        recommended_model_installed,
        legacy_artifacts,
        deprecated_whisper_quant,
        state,
        now_epoch_secs: now_epoch_secs(),
    }
}

fn is_model_installed_for(engine: &str, model: &str) -> bool {
    crate::model_catalog::model_health(engine, model) == crate::model_catalog::ModelHealth::Present
}

/// Pure advisor evaluation: turns [`AdvisorInput`] into an [`AdvisorReport`].
pub fn analyze(input: &AdvisorInput, include_dismissed: bool) -> AdvisorReport {
    let raw_suggestions = rules::evaluate(input);
    let mut visible = Vec::new();
    let mut dismissed_count = 0usize;

    for mut suggestion in raw_suggestions {
        if let Some(entry) = input.state.active_dismissal(
            &suggestion.id,
            &suggestion.evidence_fingerprint,
            input.now_epoch_secs,
        ) {
            dismissed_count += 1;
            suggestion.status = match entry.snooze_until_epoch_secs {
                Some(until) => SuggestionStatus::Snoozed {
                    until_epoch_secs: until,
                },
                None => SuggestionStatus::Dismissed,
            };
            if include_dismissed {
                visible.push(suggestion);
            }
        } else {
            suggestion.status = SuggestionStatus::Open;
            visible.push(suggestion);
        }
    }

    let open_count = visible
        .iter()
        .filter(|s| s.status == SuggestionStatus::Open)
        .count();

    AdvisorReport {
        schema: SCHEMA_VERSION,
        healthy: open_count == 0,
        config_path: input.config_path.as_ref().map(|p| p.display().to_string()),
        effective_settings: input.effective_settings.clone(),
        configured: ConfiguredSummary::from_config(&input.config),
        detected: input.detected.clone(),
        verified_acceleration: input.verified_acceleration.clone(),
        benchmark: input.state.benchmark.clone(),
        suggestions: visible,
        dismissed_count,
        undo_available: input.state.last_undo.as_ref().map(UndoSummary::from),
    }
}

/// Format a human-readable report for `voxtype advise`.
pub fn format_text_report(report: &AdvisorReport) -> String {
    let mut out = String::new();
    out.push_str("Voxtype Configuration Advisor\n");
    if let Some(path) = &report.config_path {
        out.push_str(&format!("  Config:  {path}\n"));
    }
    out.push_str(&format!(
        "  Engine:  {} / {} (language: {})\n",
        report.configured.engine, report.configured.model, report.configured.language
    ));
    out.push_str(&format!(
        "  Session: {}{}\n",
        report.detected.display_server,
        report
            .detected
            .desktop
            .as_deref()
            .map(|d| format!(" ({d})"))
            .unwrap_or_default()
    ));
    out.push_str(&format!(
        "  Accel:   {} (verified runtime state; config intent is separate)\n",
        report.verified_acceleration.state
    ));
    if let Some(dev) = &report.verified_acceleration.device {
        out.push_str(&format!("  Device:  {dev}\n"));
    }

    if !report.detected.probe_failures.is_empty() {
        out.push_str("\nProbe notes:\n");
        for note in &report.detected.probe_failures {
            out.push_str(&format!("  ! {note}\n"));
        }
    }

    out.push('\n');
    if report.healthy && report.suggestions.is_empty() {
        out.push_str("✓ Configuration looks healthy — no suggestions.\n");
    } else {
        for s in &report.suggestions {
            let status_tag = match s.status {
                SuggestionStatus::Open => "",
                SuggestionStatus::Dismissed => " [dismissed]",
                SuggestionStatus::Snoozed { .. } => " [snoozed]",
            };
            let est_tag = if s.is_estimate {
                "estimate"
            } else {
                "measured"
            };
            out.push_str(&format!(
                "[{}] {} ({}, {}, {}){}\n",
                s.id,
                s.title,
                s.category.label(),
                s.confidence.label(),
                est_tag,
                status_tag
            ));
            out.push_str(&format!("  {}\n", s.summary));
            out.push_str(&format!("  Benefit:  {}\n", s.benefit));
            out.push_str(&format!("  Downside: {}\n", s.downside));
            if !s.evidence.is_empty() {
                out.push_str("  Evidence:\n");
                for e in &s.evidence {
                    let kind = if e.measured { "measured" } else { "estimate" };
                    out.push_str(&format!("    - [{} / {}] {}\n", e.source, kind, e.detail));
                }
            }
            if !s.prerequisites.is_empty() {
                out.push_str("  Prerequisites:\n");
                for p in &s.prerequisites {
                    let mark = if p.met { "✓" } else { "✗" };
                    out.push_str(&format!("    {mark} {}\n", p.description));
                    if let Some(cmd) = &p.command {
                        out.push_str(&format!("      Run: {cmd}\n"));
                    }
                }
            }
            if s.applicable {
                out.push_str(&format!(
                    "  Action:   voxtype advise review {}  |  voxtype advise apply {}\n",
                    s.id, s.id
                ));
            } else if let Some(reason) = &s.unavailable_reason {
                out.push_str(&format!("  Cannot apply automatically: {reason}\n"));
            }
            out.push('\n');
        }
    }

    if report.dismissed_count > 0 {
        out.push_str(&format!(
            "({} dismissed/snoozed suggestion(s) hidden; pass --show-dismissed to view)\n",
            report.dismissed_count
        ));
    }
    if let Some(undo) = &report.undo_available {
        out.push_str(&format!(
            "Undo available for '{}': run `voxtype advise undo`\n",
            undo.suggestion_id
        ));
    }

    out
}

/// Helper to check whether `output.mode` is `Type`.
pub(crate) fn output_mode_is_type(config: &Config) -> bool {
    config.output.mode == OutputMode::Type
}

/// Helper to check whether the active engine is Whisper local mode.
pub(crate) fn is_whisper_local(config: &Config) -> bool {
    config.engine == TranscriptionEngine::Whisper
        && config.whisper.effective_mode() == crate::config::WhisperMode::Local
}
