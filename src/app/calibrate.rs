//! `voxtype setup calibrate`: guided voice calibration CLI handler (#989).
//!
//! Walks the user through reading short prompted phrases with live microphone
//! level feedback, evaluates shortlisted local models on those takes, displays
//! a structured side-by-side comparison, and writes `config.toml` only if the
//! user explicitly accepts a recommendation.

use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;

use serde::Serialize;
use voxtype::calibration::{
    build_shortlist, compare_candidates, default_phrases, evaluate_shortlist,
    execute_review_decision, format_recommendation_summary, parse_candidate_list,
    parse_custom_phrases, run_guided_recording, CalibrationPolicy, CalibrationSessionDir,
    ComparisonReport, CurrentSetup, HardwareBudget, MicRecordingHarness, RecordingSessionOutcome,
    ReviewDecision, ScoringWeights, VoxtypeTranscriberEvaluator,
};
use voxtype::config::Config;

/// CLI options for `voxtype setup calibrate`.
pub(crate) struct CalibrateArgs {
    pub json: bool,
    pub phrases: Option<String>,
    pub candidates: Option<String>,
    pub dry_run: bool,
    pub yes: bool,
    pub keep_recordings: bool,
    pub allow_download: bool,
    pub max_candidates: Option<usize>,
    pub timeout_secs: Option<u64>,
}

/// Machine-readable output for `voxtype setup calibrate --json`.
#[derive(Debug, Serialize)]
struct CalibrateJsonOutput {
    current: CurrentSetup,
    skipped: bool,
    dry_run: bool,
    applied: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    applied_path: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    report: Option<ComparisonReport>,
}

pub(crate) async fn run(
    config: &Config,
    cli_config: Option<PathBuf>,
    args: CalibrateArgs,
) -> anyhow::Result<()> {
    let current = CurrentSetup::from_config(config);
    let phrases = match args.phrases.as_deref() {
        Some(spec) => {
            let parsed = parse_custom_phrases(spec)?;
            if parsed.is_empty() {
                anyhow::bail!("--phrases produced no usable phrases");
            }
            parsed
        }
        None => default_phrases(),
    };

    let explicit_candidates = match args.candidates.as_deref() {
        Some(spec) => Some(parse_candidate_list(spec).map_err(anyhow::Error::msg)?),
        None => None,
    };

    let mut hardware = HardwareBudget::detect();
    if let Some(limit) = args.max_candidates {
        hardware.max_candidates = limit.max(1);
    }
    if let Some(timeout) = args.timeout_secs {
        hardware.max_phrase_timeout_secs = timeout.max(1);
    }

    let policy = CalibrationPolicy {
        allow_cloud: false,
        allow_download: args.allow_download,
    };

    let models_dir = Config::models_dir();
    let shortlist = build_shortlist(
        config,
        explicit_candidates.as_deref(),
        &models_dir,
        &hardware,
        policy,
    );

    if shortlist.eligible.is_empty() {
        let report = compare_candidates(
            vec![],
            shortlist.excluded,
            &hardware,
            ScoringWeights::DEFAULT,
        );
        if args.json {
            let out = CalibrateJsonOutput {
                current,
                skipped: false,
                dry_run: args.dry_run,
                applied: false,
                applied_path: None,
                report: Some(report),
            };
            println!("{}", serde_json::to_string_pretty(&out)?);
        } else {
            print!("{}", format_recommendation_summary(&report, &current));
            if !shortlist.needs_download.is_empty() {
                println!("Models available to download:");
                for m in &shortlist.needs_download {
                    println!(
                        "  voxtype setup --download --model {}",
                        voxtype::model_catalog::download_arg(&m.engine, &m.model)
                            .unwrap_or_else(|| m.model.clone())
                    );
                }
            } else {
                println!(
                    "Download at least one local model first, e.g. `voxtype setup first-run --download`."
                );
            }
        }
        return Ok(());
    }

    if !args.json {
        println!("Guided Voice Calibration");
        println!("========================");
        println!(
            "You will read {} short phrase(s). Temporary recordings stay local and are deleted when calibration ends.",
            phrases.len()
        );
        println!(
            "Shortlisted models ({}): {}",
            shortlist.eligible.len(),
            shortlist
                .eligible
                .iter()
                .map(|c| format!("{}:{}", c.engine, c.model))
                .collect::<Vec<_>>()
                .join(", ")
        );
        if args.dry_run {
            println!("Dry-run mode: your config.toml will not be modified.");
        }
    }

    // Ephemeral scratch directory — automatically deleted on Drop unless
    // `--keep-recordings` was explicitly requested.
    let session_dir = CalibrationSessionDir::new(args.keep_recordings)?;
    let mut harness = MicRecordingHarness::new(config.audio.clone());
    let takes = match run_guided_recording(&phrases, &mut harness, &session_dir, 3).await? {
        RecordingSessionOutcome::Completed(takes) => takes,
        RecordingSessionOutcome::Skipped => {
            if args.json {
                let out = CalibrateJsonOutput {
                    current,
                    skipped: true,
                    dry_run: args.dry_run,
                    applied: false,
                    applied_path: None,
                    report: None,
                };
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                println!(
                    "\nCalibration skipped. Your current setup ({}:{}) is unchanged.",
                    current.engine, current.model
                );
            }
            return Ok(());
        }
    };

    if !args.json {
        println!(
            "\nEvaluating {} model(s) on {} recorded phrase(s)...",
            shortlist.eligible.len(),
            takes.len()
        );
    }

    let evaluator = VoxtypeTranscriberEvaluator::new(config.clone(), policy);
    let (measurements, excluded) = evaluate_shortlist(&shortlist, &takes, &hardware, &evaluator);
    let report = compare_candidates(measurements, excluded, &hardware, ScoringWeights::DEFAULT);

    let decision = if args.dry_run || report.suggested_candidate().is_none() {
        ReviewDecision::KeepCurrent
    } else if args.yes {
        ReviewDecision::AcceptRecommended
    } else if args.json || !io::stdin().is_terminal() {
        ReviewDecision::KeepCurrent
    } else {
        print!("{}", format_recommendation_summary(&report, &current));
        prompt_review_decision(&report)?
    };

    let applied_path = if decision == ReviewDecision::KeepCurrent {
        None
    } else {
        let path = super::config_set::resolve_config_path_for_write(cli_config)?;
        execute_review_decision(decision, &report, path, &models_dir)?
    };

    if args.json {
        let out = CalibrateJsonOutput {
            current,
            skipped: false,
            dry_run: args.dry_run,
            applied: applied_path.is_some(),
            applied_path,
            report: Some(report),
        };
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        if args.dry_run || args.yes || !io::stdin().is_terminal() {
            print!("{}", format_recommendation_summary(&report, &current));
        }
        if let Some(ref path) = applied_path {
            if let Some((rec_engine, rec_model)) = report.suggested_candidate() {
                println!(
                    "Calibration complete: activated {rec_engine}:{rec_model} in {}.",
                    path.display()
                );
            } else {
                println!(
                    "Calibration complete: saved configuration to {}.",
                    path.display()
                );
            }
            println!("Restart the daemon if running: systemctl --user restart voxtype");
        } else if args.dry_run {
            if let Some((rec_engine, rec_model)) = report.suggested_candidate() {
                println!(
                    "Dry-run complete: recommended {rec_engine}:{rec_model}. config.toml was left unchanged."
                );
                println!(
                    "Apply it anytime with: voxtype config select-model {rec_engine} {rec_model}"
                );
            } else {
                println!("Dry-run complete: config.toml was left unchanged.");
            }
        } else {
            println!(
                "Kept current setup ({}:{}). config.toml was left unchanged.",
                current.engine, current.model
            );
        }
        if session_dir.is_kept() {
            println!("Recordings kept in: {}", session_dir.path().display());
        }
    }

    Ok(())
}

fn prompt_review_decision(report: &ComparisonReport) -> io::Result<ReviewDecision> {
    let Some((rec_engine, rec_model)) = report.suggested_candidate() else {
        return Ok(ReviewDecision::KeepCurrent);
    };

    println!("Choose an action:");
    println!("  [a] Accept recommendation ({rec_engine}:{rec_model})");
    if report.ranked.len() > 1 {
        println!(
            "  [1-{}] Choose a specific ranked model from the table",
            report.ranked.len()
        );
    }
    println!("  [k] Keep current setup (default)");
    print!("Selection [k]: ");
    io::stdout().flush()?;

    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    let trimmed = input.trim().to_ascii_lowercase();
    if trimmed.is_empty() || trimmed == "k" || trimmed == "keep" || trimmed == "n" {
        return Ok(ReviewDecision::KeepCurrent);
    }
    if trimmed == "a" || trimmed == "accept" || trimmed == "y" || trimmed == "yes" {
        return Ok(ReviewDecision::AcceptRecommended);
    }
    if let Ok(rank) = trimmed.parse::<usize>() {
        if let Some(chosen) = report.ranked.get(rank.saturating_sub(1)) {
            if rank >= 1 {
                return Ok(ReviewDecision::ChooseManual {
                    engine: chosen.engine.clone(),
                    model: chosen.model.clone(),
                });
            }
        }
    }
    Ok(ReviewDecision::KeepCurrent)
}
