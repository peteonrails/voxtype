//! Build & Runtime page: Voxtype 2.0 single-binary runtime, GPU/SIMD status,
//! and 1.x upgrade cleanup.
//!
//! Voxtype 2.0 ships as a single unified binary with runtime CPU SIMD dispatch
//! and Vulkan GPU `dlopen` loading, retiring 1.x multi-binary variant switching.
//! This page surfaces runtime hardware status alongside R2 legacy-artifact
//! cleanup, R3 1.x model migration, Health advisor, and Guided Calibration.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    text::{Line, Span},
    Frame,
};

use crate::recommend::{AcceleratorKind, DeviceUsability, HardwareProbe};
use crate::setup::legacy_cleanup::LegacyReport;
use crate::setup::vulkan_check::{self, Storage16, VulkanFacts};

use super::app::{Action, App};
use super::common::{self, FormRowSpec};
use super::section::Section;
use super::theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Binary,
    CpuSimd,
    VulkanGpu,
    LegacyArtifacts,
    ModelMigration,
    HealthAdvisor,
    VoiceCalibration,
}

impl Row {
    pub const ALL: &'static [Row] = &[
        Row::Binary,
        Row::CpuSimd,
        Row::VulkanGpu,
        Row::LegacyArtifacts,
        Row::ModelMigration,
        Row::HealthAdvisor,
        Row::VoiceCalibration,
    ];
}

/// Detect runtime facts for the Build/Runtime page without blocking tests on
/// live host probes.
pub fn load_runtime_facts() -> (HardwareProbe, VulkanFacts) {
    if cfg!(test) {
        let probe = HardwareProbe::synthetic_fast_cpu(16_384);
        let vulkan = VulkanFacts {
            binary_needs_avx2: false,
            cpu_has_avx2: probe.cpu.avx2,
            storage16: Storage16::Unknown,
        };
        (probe, vulkan)
    } else {
        let probe = HardwareProbe::detect();
        let vulkan = vulkan_check::detect(false);
        (probe, vulkan)
    }
}

pub fn simd_summary(probe: &HardwareProbe) -> String {
    let mut features = Vec::new();
    if probe.cpu.avx512 {
        features.push("AVX-512");
    }
    if probe.cpu.avx2 {
        features.push("AVX2");
    }
    if probe.cpu.neon {
        features.push("NEON");
    }
    if features.is_empty() {
        format!("{} (runtime dispatch)", probe.cpu.best_kernel)
    } else {
        format!("{} ({})", features.join(" + "), probe.cpu.best_kernel)
    }
}

pub fn vulkan_summary(probe: &HardwareProbe, vulkan: &VulkanFacts) -> String {
    if let Some(blocker) = vulkan_check::blocker(vulkan) {
        return format!("Blocked ({})", blocker.summary());
    }
    let usable_gpu = probe.devices.iter().find(|d| {
        matches!(
            d.kind,
            AcceleratorKind::DiscreteGpu
                | AcceleratorKind::IntegratedGpu
                | AcceleratorKind::AppleMetal
        ) && d.usability == DeviceUsability::Usable
    });
    if let Some(dev) = usable_gpu {
        return format!("Ready ({} · {})", dev.name, dev.driver);
    }
    let unusable_gpu = probe.devices.iter().find(|d| {
        matches!(
            d.kind,
            AcceleratorKind::DiscreteGpu | AcceleratorKind::IntegratedGpu
        ) && d.usability != DeviceUsability::Usable
    });
    if let Some(dev) = unusable_gpu {
        return format!("CPU fallback ({})", dev.name);
    }
    "CPU runtime (no Vulkan GPU active)".to_string()
}

pub fn legacy_summary(report: &LegacyReport) -> String {
    if report.is_empty() {
        "Clean (no 1.x binaries or overrides)".to_string()
    } else {
        let fixable = report.user_fixable_count();
        let total = report.artifacts.len();
        if fixable > 0 {
            format!("{total} found ({fixable} user-fixable)")
        } else {
            format!("{total} found (manual command)")
        }
    }
}

pub fn migration_summary(app: &App) -> (bool, String) {
    let Some(status) = &app.upgrade_status else {
        return (false, "Up to date (2.0 GGUF/Whisper)".to_string());
    };
    let has_primary = !status.offers.is_empty() || status.removal_notice.is_some();
    let profile_count = status.profile_offers.len();
    let disk_count = status.models_dir_artifacts.len();
    if has_primary || profile_count > 0 {
        let mut parts = Vec::new();
        if has_primary {
            parts.push("active config".to_string());
        }
        if profile_count > 0 {
            parts.push(format!("{profile_count} profile(s)"));
        }
        (
            true,
            format!("Migration needed ({}) — Enter to migrate", parts.join(", ")),
        )
    } else if status.cleanup.is_some() || disk_count > 0 {
        (
            false,
            format!("{disk_count} 1.x model file(s) on disk — Enter to manage"),
        )
    } else {
        (false, "Up to date (2.0 GGUF/Whisper)".to_string())
    }
}

pub fn rows(app: &App) -> Vec<FormRowSpec> {
    let cursor = app.build_cursor.min(Row::ALL.len() - 1);
    let probe = app
        .runtime_probe
        .clone()
        .unwrap_or_else(|| HardwareProbe::synthetic_fast_cpu(16_384));
    let vulkan = app.vulkan_facts.clone().unwrap_or(VulkanFacts {
        binary_needs_avx2: false,
        cpu_has_avx2: probe.cpu.avx2,
        storage16: Storage16::Unknown,
    });
    let (migration_attention, migration_val) = migration_summary(app);
    let legacy_attention = !app.legacy_report.is_empty();
    let advisor_val = match &app.health {
        Some(report) if !report.suggestions.is_empty() => {
            format!(
                "{} suggestion(s) — Enter to open Health",
                report.suggestions.len()
            )
        }
        Some(_) => "Healthy — Enter to open Health".to_string(),
        None => "Open Health advisor".to_string(),
    };

    Row::ALL
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let focused = i == cursor;
            match row {
                Row::Binary => FormRowSpec::new(
                    focused,
                    "Runtime",
                    format!("Voxtype {} single binary", env!("CARGO_PKG_VERSION")),
                ),
                Row::CpuSimd => FormRowSpec::new(focused, "CPU SIMD", simd_summary(&probe)),
                Row::VulkanGpu => {
                    FormRowSpec::new(focused, "GPU / Vulkan", vulkan_summary(&probe, &vulkan))
                }
                Row::LegacyArtifacts => {
                    let spec = FormRowSpec::action(
                        focused,
                        "1.x cleanup",
                        legacy_summary(&app.legacy_report),
                    );
                    if legacy_attention {
                        spec.attention()
                    } else {
                        spec
                    }
                }
                Row::ModelMigration => {
                    let spec = FormRowSpec::action(focused, "1.x models", migration_val.clone());
                    if migration_attention {
                        spec.attention()
                    } else {
                        spec
                    }
                }
                Row::HealthAdvisor => {
                    FormRowSpec::action(focused, "Config advisor", advisor_val.clone())
                }
                Row::VoiceCalibration => {
                    FormRowSpec::action(focused, "Voice calibration", "Run guided calibration")
                }
            }
        })
        .collect()
}

fn guidance(app: &App) -> Vec<Line<'static>> {
    let cursor = app.build_cursor.min(Row::ALL.len() - 1);
    let row = Row::ALL[cursor];
    let text = |s: String| Line::from(s);
    let dim = |s: String| Line::from(Span::styled(s, theme::muted()));

    match row {
        Row::Binary => vec![
            text(format!(
                "Single unified 2.0 binary at {}. Local engines (Whisper, Parakeet, \
                 Cohere, GGUF) and cloud providers run in one binary with no 1.x \
                 variant switching.",
                app.inventory.binary_path.display()
            )),
            dim("Companion binaries (voxtype-osd*, voxtype-audio-bridge, voxtype-meetings-gtk4) remain dedicated helper executables.".into()),
        ],
        Row::CpuSimd => {
            let probe = app
                .runtime_probe
                .as_ref()
                .cloned()
                .unwrap_or_else(|| HardwareProbe::synthetic_fast_cpu(16_384));
            vec![
                text(format!(
                    "Detected {} ({} cores, {} MiB RAM). Voxtype 2.0 selects the \
                     fastest SIMD kernel at runtime rather than shipping separate \
                     AVX2/AVX-512 binaries.",
                    probe.cpu.best_kernel, probe.cpu.cores, probe.cpu.total_ram_mb
                )),
                dim("Compiled capabilities: ".to_string() + &app.inventory.compiled_features.join(", ")),
            ]
        }
        Row::VulkanGpu => {
            let mut lines = vec![text(
                "Voxtype 2.0 loads Vulkan dynamically (dlopen) when a compatible GPU \
                 and driver are available, and falls back to CPU SIMD automatically."
                    .to_string(),
            )];
            if let Some(probe) = &app.runtime_probe {
                for dev in &probe.devices {
                    if matches!(
                        dev.kind,
                        AcceleratorKind::DiscreteGpu
                            | AcceleratorKind::IntegratedGpu
                            | AcceleratorKind::AppleMetal
                            | AcceleratorKind::HexagonNpu
                    ) {
                        let status = match dev.usability {
                            DeviceUsability::Usable => "usable".to_string(),
                            DeviceUsability::DetectedUnverified => "unverified".to_string(),
                            DeviceUsability::Unusable => dev
                                .reason
                                .clone()
                                .unwrap_or_else(|| "unusable".to_string()),
                        };
                        lines.push(dim(format!("{} ({}): {}", dev.name, dev.driver, status)));
                    }
                }
            }
            lines
        }
        Row::LegacyArtifacts => {
            if app.legacy_report.is_empty() {
                vec![
                    text("No leftover 1.x variant binaries, wrapper shims, or stale systemd overrides were detected.".into()),
                    dim("Checks /usr/lib/voxtype, /usr/bin/voxtype, ~/.local/bin, and ~/.config/systemd/user.".into()),
                ]
            } else {
                let mut lines = vec![Line::from(Span::styled(
                    format!(
                        "Found {} stale 1.x artifact(s). Press Enter to run guided user-path cleanup (`voxtype setup migrate --cleanup-binaries`).",
                        app.legacy_report.artifacts.len()
                    ),
                    theme::warn(),
                ))];
                for item in app.legacy_report.artifacts.iter().take(6) {
                    lines.push(text(format!("• {}", item.detail)));
                    if !(item.writable_by_user && item.safe_auto_fix) {
                        lines.push(dim(format!("  Run: {}", item.remediation_command)));
                    }
                }
                lines
            }
        }
        Row::ModelMigration => {
            let mut lines = Vec::new();
            if let Some(status) = &app.upgrade_status {
                if let Some(notice) = &status.removal_notice {
                    lines.push(Line::from(Span::styled(
                        notice.message.clone(),
                        theme::warn(),
                    )));
                }
                for offer in &status.offers {
                    lines.push(text(format!(
                        "• {}: {} -> {}/{}",
                        offer.id, offer.title, offer.engine, offer.model
                    )));
                }
                for prof in &status.profile_offers {
                    lines.push(text(format!(
                        "• [profiles.{}]: {}/{} needs migration",
                        prof.profile, prof.current.engine, prof.current.model
                    )));
                }
                if !status.models_dir_artifacts.is_empty() {
                    lines.push(dim(format!(
                        "{} 1.x model file(s)/dir(s) on disk. Old files are never deleted automatically; run `voxtype setup migrate --cleanup` when ready.",
                        status.models_dir_artifacts.len()
                    )));
                }
            }
            if lines.is_empty() {
                lines.push(text(
                    "Active config and models use supported 2.0 GGUF / Whisper formats.".into(),
                ));
            }
            lines.push(dim(
                "Press Enter to run `voxtype setup migrate` in the terminal.".into(),
            ));
            lines
        }
        Row::HealthAdvisor => vec![
            text("Open the Health page to review configuration advisor recommendations with measured hardware evidence, diff previews, and one-key undo.".into()),
            dim("Press Enter to jump to Health (same report as `voxtype advise`).".into()),
        ],
        Row::VoiceCalibration => vec![
            text("Run Guided Voice Calibration (`voxtype setup calibrate`) to test shortlisted local models on your own voice and microphone.".into()),
            dim("Temporary recordings stay local and are deleted when calibration ends; config.toml changes only if you accept.".into()),
        ],
    }
}

pub fn render(f: &mut Frame, area: Rect, app: &App) {
    app.set_page_message(None);
    common::render_form_with_guidance(f, area, app, None, &rows(app), guidance(app));
}

pub fn handle_key(app: &mut App, key: KeyEvent) -> Action {
    let len = Row::ALL.len();
    match key.code {
        KeyCode::Up | KeyCode::Char('k') => {
            app.build_cursor = app.build_cursor.saturating_sub(1);
            Action::None
        }
        KeyCode::Down | KeyCode::Char('j') => {
            app.build_cursor = (app.build_cursor + 1).min(len.saturating_sub(1));
            Action::None
        }
        KeyCode::Char('r') => {
            app.refresh_inventory();
            let (probe, vulkan) = load_runtime_facts();
            app.runtime_probe = Some(probe);
            app.vulkan_facts = Some(vulkan);
            app.notice = Some((
                super::common::FeedbackLevel::Ok,
                "Refreshed 2.0 runtime and upgrade status".to_string(),
            ));
            Action::None
        }
        KeyCode::Enter => match Row::ALL.get(app.build_cursor).copied() {
            Some(Row::LegacyArtifacts) if !app.legacy_report.is_empty() => {
                Action::CleanupLegacyBinaries
            }
            Some(Row::ModelMigration) => Action::RunMigrate,
            Some(Row::HealthAdvisor) => {
                app.jump_to_section(Section::Health);
                Action::None
            }
            Some(Row::VoiceCalibration) => Action::RunCalibrate,
            _ => Action::None,
        },
        _ => Action::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_rows_cover_simd_vulkan_and_cleanup() {
        let mut app = App::new(false);
        app.jump_to_section(Section::Build);
        let list = rows(&app);
        let labels: Vec<&str> = list.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Runtime",
                "CPU SIMD",
                "GPU / Vulkan",
                "1.x cleanup",
                "1.x models",
                "Config advisor",
                "Voice calibration",
            ]
        );
        let joined: String = list
            .iter()
            .map(|r| format!("{}={}", r.label, r.value))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(joined.contains("single binary"), "{joined}");
        assert!(!joined.contains("voxtype-avx2"), "{joined}");
        assert!(!joined.contains("onnx-"), "{joined}");
        assert!(!joined.contains("variant"), "{joined}");
    }
}
