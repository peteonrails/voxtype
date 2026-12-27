//! Structured recommendation summary and safe configuration application (#988).
//!
//! Renders a clear side-by-side comparison of every measured and excluded
//! candidate (engine, model, accuracy, latency/RTF, memory, size, composite
//! score, and winner/tie explanation) and applies an accepted recommendation
//! through [`crate::config_set::select_model_in`], using the exact same
//! `ConfigEditor` + validation pipeline as `voxtype config select-model`.
//!
//! Nothing is written to `config.toml` until the user explicitly accepts.

use crate::calibration::scoring::{ComparisonReport, SelectionOutcome};
use crate::config::Config;
use crate::config_set::{self, ConfigSetError};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Summary of the user's currently configured setup before calibration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurrentSetup {
    pub engine: String,
    pub model: String,
}

impl CurrentSetup {
    pub fn from_config(config: &Config) -> Self {
        Self {
            engine: config.engine.name().to_string(),
            model: config.model_name().to_string(),
        }
    }
}

/// User decision after reviewing the calibration recommendation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewDecision {
    /// Apply the recommended `(engine, model)` pair.
    AcceptRecommended,
    /// Apply a manually selected candidate `(engine, model)` from the ranked list.
    ChooseManual { engine: String, model: String },
    /// Leave `config.toml` completely untouched.
    KeepCurrent,
}

/// Format bytes as a compact human-readable string (e.g. `740 MB`, `1.5 GB`).
pub fn format_size_bytes(bytes: u64) -> String {
    if bytes == 0 {
        "-".to_string()
    } else if bytes >= 1_000_000_000 {
        format!("{:.1} GB", bytes as f64 / 1e9)
    } else {
        format!("{:.0} MB", bytes as f64 / 1e6)
    }
}

/// Render a human-readable side-by-side comparison table and recommendation summary.
pub fn format_recommendation_summary(report: &ComparisonReport, current: &CurrentSetup) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "\nGuided Voice Calibration Results");
    let _ = writeln!(out, "================================");
    let _ = writeln!(
        out,
        "Current setup: {}:{} | Budget: {} MB RAM{}",
        current.engine,
        current.model,
        report.hardware.available_ram_mb,
        if report.hardware.has_gpu {
            " (GPU detected)"
        } else {
            " (CPU)"
        }
    );
    let _ = writeln!(out);

    if !report.ranked.is_empty() {
        let _ = writeln!(
            out,
            "{:<4} {:<10} {:<32} {:>7} {:>7} {:>8} {:>7} {:>7} {:>6}",
            "Rank", "Engine", "Model", "WER", "CER", "Latency", "RTF", "Memory", "Score"
        );
        let _ = writeln!(out, "{}", "-".repeat(96));

        for c in &report.ranked {
            let marker = if c.tied_for_first {
                format!("#{}*", c.rank)
            } else {
                format!("#{}", c.rank)
            };
            let model_col = truncate_label(&c.model, 32);
            let _ = writeln!(
                out,
                "{:<4} {:<10} {:<32} {:>6.1}% {:>6.1}% {:>6.0}ms {:>6.2}x {:>5}MB {:>5.1}%",
                marker,
                c.engine,
                model_col,
                c.normalized_wer * 100.0,
                c.normalized_cer * 100.0,
                c.mean_latency_ms,
                c.mean_rtf,
                c.memory_mb,
                c.composite_score * 100.0,
            );
        }
        let _ = writeln!(out);
    }

    if !report.excluded.is_empty() {
        let _ = writeln!(out, "Excluded models (not ranked):");
        for ex in &report.excluded {
            let size = format_size_bytes(ex.size_bytes);
            let _ = writeln!(
                out,
                "  - {}:{} ({}) — {}",
                ex.engine, ex.model, size, ex.reason
            );
        }
        let _ = writeln!(out);
    }

    match &report.outcome {
        SelectionOutcome::Winner {
            engine,
            model,
            explanation,
            ..
        } => {
            let _ = writeln!(out, "Recommendation: {}:{}", engine, model);
            let _ = writeln!(out, "  {}", explanation);
        }
        SelectionOutcome::Tie {
            suggested,
            explanation,
            ..
        } => {
            let _ = writeln!(
                out,
                "Recommendation (tie): {}:{} (suggested default)",
                suggested.engine, suggested.model
            );
            let _ = writeln!(out, "  {}", explanation);
        }
        SelectionOutcome::NoEligibleCandidates { explanation } => {
            let _ = writeln!(out, "No recommendation available: {}", explanation);
        }
    }

    let _ = writeln!(out, "\nNote: {}", report.disclaimer);
    out
}

fn truncate_label(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut truncated: String = s.chars().take(max.saturating_sub(1)).collect();
        truncated.push('…');
        truncated
    }
}

/// Apply an accepted `(engine, model)` recommendation to `config_path` using
/// the same `ConfigEditor` and model-selection validation pipeline as
/// `voxtype config select-model`.
///
/// Comments and unrelated keys are preserved. If validation fails, the config
/// file is left unchanged.
pub fn apply_recommendation(
    config_path: PathBuf,
    engine: &str,
    model: &str,
    models_dir: &Path,
) -> Result<PathBuf, ConfigSetError> {
    config_set::select_model_in(config_path, engine, model, None, models_dir, false)
}

/// Execute the user's review decision. Returns `Ok(Some(path))` if a new model
/// was written, or `Ok(None)` if the user kept their current setup (leaving
/// `config.toml` untouched).
pub fn execute_review_decision(
    decision: ReviewDecision,
    report: &ComparisonReport,
    config_path: PathBuf,
    models_dir: &Path,
) -> Result<Option<PathBuf>, ConfigSetError> {
    match decision {
        ReviewDecision::KeepCurrent => Ok(None),
        ReviewDecision::AcceptRecommended => {
            let Some((engine, model)) = report.suggested_candidate() else {
                return Ok(None);
            };
            apply_recommendation(config_path, engine, model, models_dir).map(Some)
        }
        ReviewDecision::ChooseManual { engine, model } => {
            apply_recommendation(config_path, &engine, &model, models_dir).map(Some)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calibration::scoring::{
        compare_candidates, CandidateMeasurement, HardwareBudget, PhraseMeasurement, ScoringWeights,
    };

    fn sample_report() -> ComparisonReport {
        let measurements = vec![
            CandidateMeasurement {
                engine: "whisper".into(),
                model: "base.en".into(),
                display_name: "Whisper (base.en)".into(),
                size_bytes: 142_000_000,
                memory_mb: 300,
                load_ms: Some(120),
                backend: Some("cpu".into()),
                phrases: vec![PhraseMeasurement {
                    phrase_id: "p1".into(),
                    reference: "please check the schedule".into(),
                    hypothesis: "please check the schedule".into(),
                    audio_duration_secs: 2.5,
                    inference_ms: 250,
                }],
            },
            CandidateMeasurement {
                engine: "whisper".into(),
                model: "tiny.en".into(),
                display_name: "Whisper (tiny.en)".into(),
                size_bytes: 39_000_000,
                memory_mb: 200,
                load_ms: Some(60),
                backend: Some("cpu".into()),
                phrases: vec![PhraseMeasurement {
                    phrase_id: "p1".into(),
                    reference: "please check the schedule".into(),
                    hypothesis: "please deck the kettle".into(),
                    audio_duration_secs: 2.5,
                    inference_ms: 150,
                }],
            },
        ];
        compare_candidates(
            measurements,
            vec![],
            &HardwareBudget::default(),
            ScoringWeights::DEFAULT,
        )
    }

    #[test]
    fn summary_contains_metrics_and_disclaimer() {
        let report = sample_report();
        let current = CurrentSetup {
            engine: "whisper".into(),
            model: "tiny.en".into(),
        };
        let text = format_recommendation_summary(&report, &current);
        assert!(text.contains("base.en"), "{text}");
        assert!(text.contains("tiny.en"), "{text}");
        assert!(text.contains("Recommendation: whisper:base.en"), "{text}");
        assert!(text.contains("not a universal ranking"), "{text}");
    }

    #[test]
    fn decline_leaves_config_untouched_and_accept_preserves_comments() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("config.toml");
        let models_dir = dir.path().join("models");
        std::fs::create_dir_all(&models_dir).unwrap();
        // Create a valid 48-byte fake ggml header (ftype = 1 / F16) for whisper base.en.
        let mut fake_ggml = b"lmgg".to_vec();
        fake_ggml.resize(44, 0);
        fake_ggml.extend_from_slice(&1i32.to_le_bytes());
        std::fs::write(models_dir.join("ggml-base.en.bin"), fake_ggml).unwrap();

        let original =
            "# Keep this comment!\nengine = \"whisper\"\n\n[whisper]\nmodel = \"tiny.en\"\n";
        std::fs::write(&cfg_path, original).unwrap();

        let report = sample_report();

        // KeepCurrent must not touch the file.
        let kept = execute_review_decision(
            ReviewDecision::KeepCurrent,
            &report,
            cfg_path.clone(),
            &models_dir,
        )
        .unwrap();
        assert!(kept.is_none());
        assert_eq!(std::fs::read_to_string(&cfg_path).unwrap(), original);

        // AcceptRecommended writes through ConfigEditor and preserves comments.
        let written = execute_review_decision(
            ReviewDecision::AcceptRecommended,
            &report,
            cfg_path.clone(),
            &models_dir,
        )
        .unwrap();
        assert_eq!(written.as_deref(), Some(cfg_path.as_path()));
        let updated = std::fs::read_to_string(&cfg_path).unwrap();
        assert!(updated.contains("# Keep this comment!"), "{updated}");
        assert!(updated.contains("model = \"base.en\""), "{updated}");
    }

    #[test]
    fn accept_fails_validation_for_missing_model_and_leaves_config_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("config.toml");
        let models_dir = dir.path().join("models");
        std::fs::create_dir_all(&models_dir).unwrap();

        let original = "engine = \"whisper\"\n\n[whisper]\nmodel = \"tiny.en\"\n";
        std::fs::write(&cfg_path, original).unwrap();

        let report = sample_report();
        let err = execute_review_decision(
            ReviewDecision::AcceptRecommended,
            &report,
            cfg_path.clone(),
            &models_dir,
        );
        assert!(err.is_err());
        assert_eq!(std::fs::read_to_string(&cfg_path).unwrap(), original);
    }
}
