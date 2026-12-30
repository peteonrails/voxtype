//! Binary-side handler for `voxtype advise` (#1012–#1016).
//!
//! Reads and acts on the shared [`voxtype::advisor`] engine so CLI, TUI, and
//! graphical settings all present the exact same suggestions and actions.

use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;
use std::time::Duration;

use voxtype::advisor::{
    self, apply_suggestion, default_state_path, format_text_report, gather_input, now_epoch_secs,
    preview_suggestion, run_local_benchmark, undo_last, AdvisorState, BenchmarkOptions,
    CliOverrides, DaemonActivity,
};
use voxtype::{config, AdviseAction};

use super::config_set::resolve_config_path_for_write;

pub(crate) fn run_advise(
    action: Option<AdviseAction>,
    json: bool,
    show_dismissed: bool,
    cli_overrides: &CliOverrides,
    config: &config::Config,
    config_path: Option<PathBuf>,
    cli_config_override: Option<PathBuf>,
) -> anyhow::Result<()> {
    let state_path = default_state_path();

    match action {
        None => {
            let input = gather_input(config, config_path.as_deref(), cli_overrides, &state_path);
            let report = advisor::analyze(&input, show_dismissed);
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print!("{}", format_text_report(&report));
            }
            Ok(())
        }
        Some(AdviseAction::Review { id }) => {
            let input = gather_input(config, config_path.as_deref(), cli_overrides, &state_path);
            let report = advisor::analyze(&input, true);
            let Some(suggestion) = report.find_suggestion(&id) else {
                eprintln!("error: suggestion '{id}' not found");
                std::process::exit(2);
            };
            let target = resolve_config_path_for_write(cli_config_override)?;
            let preview = preview_suggestion(&target, suggestion);
            if json {
                println!("{}", serde_json::to_string_pretty(&preview)?);
            } else {
                print!("{}", advisor::apply::format_preview(&preview));
            }
            Ok(())
        }
        Some(AdviseAction::Apply { id, yes }) => {
            let input = gather_input(config, config_path.as_deref(), cli_overrides, &state_path);
            let report = advisor::analyze(&input, true);
            let Some(suggestion) = report.find_suggestion(&id) else {
                eprintln!("error: suggestion '{id}' not found");
                std::process::exit(2);
            };
            let target = resolve_config_path_for_write(cli_config_override)?;
            let preview = preview_suggestion(&target, suggestion);

            if !yes && !json && io::stdin().is_terminal() {
                print!("{}", advisor::apply::format_preview(&preview));
                print!("Apply these changes? [y/N] ");
                io::stdout().flush()?;
                let mut answer = String::new();
                io::stdin().read_line(&mut answer)?;
                let ans = answer.trim().to_ascii_lowercase();
                if ans != "y" && ans != "yes" {
                    println!("Cancelled; config unchanged.");
                    return Ok(());
                }
            }

            let activity = DaemonActivity::detect(config);
            match apply_suggestion(&target, &state_path, suggestion, activity) {
                Ok(outcome) => {
                    if outcome.restart_required
                        && !outcome.restart_deferred
                        && activity == DaemonActivity::Idle
                    {
                        try_restart_systemd();
                    }
                    if json {
                        println!("{}", serde_json::to_string_pretty(&outcome)?);
                    } else {
                        println!(
                            "Applied suggestion '{}' to {}.",
                            outcome.suggestion_id, outcome.config_path
                        );
                        if outcome.restart_deferred {
                            if let Some(reason) = &outcome.defer_reason {
                                println!("Note: {reason}");
                            }
                        } else if outcome.restart_required && activity == DaemonActivity::Idle {
                            println!("Restarted voxtype daemon to apply changes.");
                        } else if outcome.restart_required {
                            println!("Restart voxtype to apply: systemctl --user restart voxtype");
                        }
                        println!("Undo anytime with: voxtype advise undo");
                    }
                    Ok(())
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    std::process::exit(1);
                }
            }
        }
        Some(AdviseAction::Dismiss { id, snooze_days }) => {
            let input = gather_input(config, config_path.as_deref(), cli_overrides, &state_path);
            let report = advisor::analyze(&input, true);
            let Some(suggestion) = report.find_suggestion(&id) else {
                eprintln!("error: suggestion '{id}' not found");
                std::process::exit(2);
            };
            let mut state = AdvisorState::load(&state_path);
            state.dismiss(
                &suggestion.id,
                &suggestion.evidence_fingerprint,
                now_epoch_secs(),
                snooze_days,
            );
            state
                .save(&state_path)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "id": suggestion.id,
                        "dismissed": true,
                        "snooze_days": snooze_days,
                    })
                );
            } else if let Some(days) = snooze_days {
                println!(
                    "Snoozed '{}' for {} day(s) (or until evidence changes).",
                    suggestion.id, days
                );
            } else {
                println!(
                    "Dismissed '{}' (will stay hidden unless evidence changes).",
                    suggestion.id
                );
            }
            Ok(())
        }
        Some(AdviseAction::Undo) => {
            let activity = DaemonActivity::detect(config);
            match undo_last(&state_path, activity) {
                Ok(outcome) => {
                    if !outcome.restart_deferred && activity == DaemonActivity::Idle {
                        try_restart_systemd();
                    }
                    if json {
                        println!("{}", serde_json::to_string_pretty(&outcome)?);
                    } else {
                        println!(
                            "Restored {} (undid '{}').",
                            outcome.config_path, outcome.suggestion_id
                        );
                        if outcome.restart_deferred {
                            if let Some(reason) = &outcome.defer_reason {
                                println!("Note: {reason}");
                            }
                        } else if activity == DaemonActivity::Idle {
                            println!("Restarted voxtype daemon with restored settings.");
                        }
                    }
                    Ok(())
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    std::process::exit(1);
                }
            }
        }
        Some(AdviseAction::Benchmark {
            consent,
            clear,
            timeout_secs,
        }) => {
            if clear {
                let mut state = AdvisorState::load(&state_path);
                let cleared = state.clear_benchmark();
                state
                    .save(&state_path)
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                if json {
                    println!("{}", serde_json::json!({ "cleared": cleared }));
                } else if cleared {
                    println!("Cleared stored local benchmark results.");
                } else {
                    println!("No stored benchmark results to clear.");
                }
                return Ok(());
            }

            let effective_consent = if consent {
                true
            } else if !json && io::stdin().is_terminal() {
                println!(
                    "This runs a local benchmark using a short synthetic WAV clip (no microphone \
                     recording, no network upload)."
                );
                print!("Proceed? [y/N] ");
                io::stdout().flush()?;
                let mut answer = String::new();
                io::stdin().read_line(&mut answer)?;
                let ans = answer.trim().to_ascii_lowercase();
                ans == "y" || ans == "yes"
            } else {
                false
            };

            let opts = BenchmarkOptions {
                consent: effective_consent,
                timeout: Duration::from_secs(timeout_secs.max(1)),
            };
            match run_local_benchmark(config, &state_path, &opts) {
                Ok(record) => {
                    if json {
                        println!("{}", serde_json::to_string_pretty(&record)?);
                    } else {
                        println!(
                            "Benchmark recorded for {} / {}:",
                            record.engine, record.model
                        );
                        println!("  Resident pass:  {} ms", record.resident_ms);
                        println!("  Isolated pass:  {} ms", record.isolated_ms);
                        if let (Some(res), Some(idle)) =
                            (record.resident_rss_mb, record.isolated_idle_rss_mb)
                        {
                            println!("  Memory (RSS):   ~{res} MiB resident vs ~{idle} MiB idle");
                        }
                        println!("  Clear anytime:  voxtype advise benchmark --clear");
                    }
                    Ok(())
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    std::process::exit(1);
                }
            }
        }
    }
}

fn try_restart_systemd() {
    let _ = std::process::Command::new("systemctl")
        .args(["--user", "restart", "voxtype"])
        .output();
}
