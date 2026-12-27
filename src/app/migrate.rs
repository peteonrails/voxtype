//! `voxtype setup migrate`: print, accept, decline or clean up model upgrade
//! offers. The decisions live in `voxtype::model_upgrade`; this file only
//! resolves paths, asks for confirmation and prints.

use std::io::{IsTerminal, Write};
use std::path::PathBuf;

use voxtype::config::{self, Config};
use voxtype::model_upgrade::migrate::{self, MigrateError, MigratePaths, SystemEnv};
use voxtype::model_upgrade::{self, UpgradeStatus};
use voxtype::setup::progress;

pub(crate) struct MigrateArgs {
    pub json: bool,
    pub accept: Option<String>,
    pub profile: Option<String>,
    /// `Some("")` declines every offer.
    pub decline: Option<String>,
    pub cleanup: bool,
    pub cleanup_binaries: bool,
    pub elevate: bool,
    pub yes: bool,
    /// stdout carries NDJSON download events only.
    pub json_progress: bool,
}

fn size(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.2} GB", bytes as f64 / 1e9)
    } else {
        format!("{:.0} MB", bytes as f64 / 1e6)
    }
}

fn format_label(format: &str) -> &str {
    match format {
        "onnx" => "ONNX",
        "gguf" => "GGUF",
        "ggml" => "Whisper",
        "ggml-deprecated" => "Whisper (deprecated quantization)",
        "openvino" => "OpenVINO",
        _ => "remote",
    }
}

fn print_status_json(
    status: &UpgradeStatus,
    legacy: &voxtype::setup::legacy_cleanup::LegacyReport,
) -> anyhow::Result<()> {
    let mut doc = serde_json::to_value(status)?;
    if let Some(obj) = doc.as_object_mut() {
        obj.insert(
            "legacy_artifacts".to_string(),
            serde_json::to_value(&legacy.artifacts)?,
        );
    }
    println!("{}", serde_json::to_string_pretty(&doc)?);
    Ok(())
}

fn print_summary(status: &UpgradeStatus, legacy: &voxtype::setup::legacy_cleanup::LegacyReport) {
    println!(
        "Current model: {} / {} ({})",
        status.current.engine,
        status.current.model,
        format_label(&status.current.format)
    );
    if status.offers.is_empty() {
        println!("\nNo model upgrade is available for this model.");
    } else {
        println!("\nOffers:");
        for offer in &status.offers {
            let mut tags = Vec::new();
            if offer.recommended {
                tags.push("recommended");
            }
            if offer.declined {
                tags.push("declined");
            }
            let tags = if tags.is_empty() {
                String::new()
            } else {
                format!(" ({})", tags.join(", "))
            };
            println!("  {}{tags}: {}", offer.id, offer.title);
            println!("      {}", offer.detail);
            if offer.download_bytes > 0 {
                println!(
                    "      Switches to {}, a {} download.",
                    offer.model,
                    size(offer.download_bytes)
                );
            } else {
                println!(
                    "      Switches to {}, which is already downloaded.",
                    offer.model
                );
            }
        }
        println!("\nAccept an offer:     voxtype setup migrate --accept <OFFER>");
        println!("Keep current model:  voxtype setup migrate --decline");
    }
    if !status.profile_offers.is_empty() {
        println!("\nProfile migrations:");
        for prof in &status.profile_offers {
            println!(
                "  [profiles.{}]: {} / {} ({})",
                prof.profile,
                prof.current.engine,
                prof.current.model,
                format_label(&prof.current.format)
            );
            for offer in &prof.offers {
                println!(
                    "    {} -> {} / {} (voxtype setup migrate --profile {} --accept {})",
                    offer.id, offer.engine, offer.model, prof.profile, offer.id
                );
            }
        }
    }
    if let Some(notice) = &status.removal_notice {
        println!("\n{}", notice.message);
    }
    if let Some(cleanup) = &status.cleanup {
        println!(
            "\n{} no longer used ({}): {}. Remove with: voxtype setup migrate --cleanup",
            old_models_label(cleanup),
            size(cleanup.bytes),
            cleanup_names(cleanup)
        );
    }
    if !status.models_dir_artifacts.is_empty() && status.cleanup.is_none() {
        println!(
            "\nFound {} 1.x model artifact(s) in models directory (kept intact until you configure a 2.0 model and run `voxtype setup migrate --cleanup`).",
            status.models_dir_artifacts.len()
        );
    }
    if !legacy.is_empty() {
        println!(
            "\nLegacy 1.x binary/systemd artifacts ({}):",
            legacy.artifacts.len()
        );
        for item in &legacy.artifacts {
            let scope = if item.is_user_auto_fixable() {
                "user-fixable".to_string()
            } else if let Some(ref pkg) = item.owned_by_package {
                format!("package: {pkg}")
            } else if item.is_elevated_auto_fixable() {
                "root-unowned".to_string()
            } else {
                "manual".to_string()
            };
            println!("  [{scope}] {}", item.detail);
        }
        if legacy.elevated_fixable_count() > 0 {
            println!("Clean up with: voxtype setup migrate --cleanup-binaries --elevate");
        } else {
            println!("Clean up with: voxtype setup migrate --cleanup-binaries");
        }
    }
}

fn fail(error: MigrateError, model: &str) -> ! {
    progress::error(model, &error.message);
    eprintln!("error: {}", error.message);
    std::process::exit(error.code);
}

/// Recompute after a change, from the config file as it now is on disk.
fn reload_status(path: &std::path::Path, fallback: &Config) -> UpgradeStatus {
    let config = config::load_config(Some(path)).unwrap_or_else(|_| fallback.clone());
    model_upgrade::status_for_config(&config)
}

fn confirm(question: &str) -> bool {
    eprint!("{question} [y/N] ");
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer).is_ok()
        && matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

pub(crate) fn run(
    config: &Config,
    cli_config: Option<PathBuf>,
    args: MigrateArgs,
) -> anyhow::Result<()> {
    let status = model_upgrade::status_for_config(config);
    let legacy_paths = voxtype::setup::legacy_cleanup::SystemPaths::live();
    let legacy = voxtype::setup::legacy_cleanup::inspect(&legacy_paths);
    let paths = MigratePaths {
        config: super::config_set::resolve_config_path_for_write(cli_config.clone())?,
        models_dir: Config::models_dir(),
        state: model_upgrade::state_path(),
    };
    let human = !args.json_progress;

    if args.cleanup_binaries {
        if legacy.is_empty() {
            if args.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "removed_paths": [],
                        "updated_paths": [],
                        "skipped_manual": [],
                        "errors": [],
                        "systemd_reload_needed": false,
                    }))?
                );
            } else {
                println!("No legacy 1.x binaries, shims, or systemd overrides found.");
            }
            return Ok(());
        }
        let user_count = legacy.user_fixable_count();
        let elevated_count = if args.elevate {
            legacy.elevated_fixable_count()
        } else {
            0
        };
        if (user_count > 0 || elevated_count > 0) && !args.yes {
            if !std::io::stdin().is_terminal() {
                fail(
                    MigrateError {
                        message: "Confirmation required. Pass --yes to remove 1.x artifacts without a prompt.".into(),
                        code: 2,
                    },
                    "cleanup-binaries",
                );
            }
            for item in legacy.artifacts.iter().filter(|a| a.is_user_auto_fixable()) {
                println!("  Remove/repair: {}", item.detail);
            }
            if args.elevate {
                for item in legacy
                    .artifacts
                    .iter()
                    .filter(|a| a.is_elevated_auto_fixable())
                {
                    println!("  Remove via pkexec: {}", item.detail);
                }
            }
            let question = if elevated_count > 0 {
                "Clean up these 1.x artifacts (administrator password will be requested for unowned system shims)?"
            } else {
                "Clean up these user-writable 1.x artifacts?"
            };
            if !confirm(question) {
                fail(
                    MigrateError {
                        message: "Cancelled. Legacy artifacts unchanged.".into(),
                        code: 1,
                    },
                    "cleanup-binaries",
                );
            }
        }
        let outcome = voxtype::setup::legacy_cleanup::cleanup_with_options(
            &legacy_paths,
            false,
            args.elevate,
        );
        if outcome.systemd_reload_needed {
            let _ = std::process::Command::new("systemctl")
                .args(["--user", "daemon-reload"])
                .status();
        }
        if args.json {
            println!("{}", serde_json::to_string_pretty(&outcome)?);
            return Ok(());
        }
        for path in &outcome.removed_paths {
            println!("Removed: {}", path.display());
        }
        for path in &outcome.updated_paths {
            println!("Updated: {}", path.display());
        }
        if outcome.systemd_reload_needed {
            println!("Reloaded systemd user daemon.");
        }
        if !outcome.skipped_manual.is_empty() {
            println!(
                "\nManual remediation required for system/package-owned/externally managed paths:"
            );
            let mut cmds = std::collections::BTreeSet::new();
            for item in &outcome.skipped_manual {
                if let Some(ref pkg) = item.owned_by_package {
                    println!("  - [package: {pkg}] {}", item.detail);
                } else {
                    println!("  - {}", item.detail);
                }
                cmds.insert(&item.remediation_command);
            }
            println!("\nRun as needed:");
            for cmd in cmds {
                println!("  {cmd}");
            }
        }
        for err in &outcome.errors {
            eprintln!("error: {err}");
        }
        return Ok(());
    }

    if let Some(id) = args.accept.as_deref() {
        let (current_model, target_profile) = if let Some(ref prof_name) = args.profile {
            let Some(prof) = status
                .profile_offers
                .iter()
                .find(|p| p.profile == *prof_name)
            else {
                fail(
                    MigrateError {
                        message: format!(
                            "Profile '{}' has no pending migration offers.",
                            prof_name
                        ),
                        code: 2,
                    },
                    prof_name,
                );
            };
            (prof.current.model.clone(), Some(prof_name.as_str()))
        } else {
            (status.current.model.clone(), None)
        };
        let offer = match migrate::find_offer_for_profile(&status, id, target_profile) {
            Ok(offer) => offer.clone(),
            Err(error) => fail(error, id),
        };
        if human {
            println!("{}", offer.title);
            println!("{}", offer.detail);
            if offer.download_bytes > 0 {
                println!("Download: {} ({})", offer.model, size(offer.download_bytes));
            } else {
                println!("{} is already downloaded.", offer.model);
            }
        }
        if !args.yes {
            if !std::io::stdin().is_terminal() {
                fail(
                    MigrateError {
                        message: "Confirmation required. Pass --yes to accept without a prompt. Config unchanged.".into(),
                        code: 2,
                    },
                    &offer.model,
                );
            }
            let question = format!("Switch from {} to {}?", current_model, offer.model);
            if !confirm(&question) {
                fail(
                    MigrateError {
                        message: "Cancelled. Config unchanged; the offer stays available.".into(),
                        code: 1,
                    },
                    &offer.model,
                );
            }
        }

        let mut env = SystemEnv::new(config.clone());
        let outcome =
            match migrate::accept_for_profile(&mut env, &paths, &status, id, target_profile) {
                Ok(outcome) => outcome,
                Err(error) => fail(error, &offer.model),
            };
        progress::done(&outcome.model);
        if human {
            println!(
                "\nSwitched to {} / {} in {}.",
                outcome.engine,
                outcome.model,
                paths.config.display()
            );
            if outcome.restarted {
                println!("voxtype restarted and is ready.");
            } else if voxtype::daemon_status::is_daemon_running() {
                println!("Restart voxtype to use the new model.");
            }
            println!(
                "Your old models are kept. After your first dictation with the new model, remove them with: voxtype setup migrate --cleanup"
            );
        }
        if args.json && human {
            let reloaded = reload_status(&paths.config, config);
            let legacy_after = voxtype::setup::legacy_cleanup::inspect(&legacy_paths);
            print_status_json(&reloaded, &legacy_after)?;
        }
        return Ok(());
    }

    if let Some(id) = args.decline.as_deref() {
        let id = (!id.is_empty()).then_some(id);
        let declined = match migrate::decline(&paths, &status, id) {
            Ok(declined) => declined,
            Err(error) => fail(error, id.unwrap_or_default()),
        };
        if args.json {
            print_status_json(&model_upgrade::status_for_config(config), &legacy)?;
            return Ok(());
        }
        if declined.is_empty() {
            println!("No offer to decline. Keeping {}.", status.current.model);
        } else {
            println!(
                "Keeping {}. Declined: {}. The offer stays listed if you change your mind.",
                status.current.model,
                declined.join(", ")
            );
        }
        if let Some(notice) = &status.removal_notice {
            println!("\n{}", notice.message);
        }
        return Ok(());
    }

    if args.cleanup {
        let Some(ref cleanup_info) = status.cleanup else {
            let err = migrate::cleanup(&paths, &status).unwrap_err();
            fail(err, "");
        };
        if !args.yes {
            if !std::io::stdin().is_terminal() {
                fail(
                    MigrateError {
                        message: "Confirmation required. Pass --yes to delete old model files without a prompt.".into(),
                        code: 2,
                    },
                    &cleanup_info.model,
                );
            }
            let question = format!(
                "Delete {} ({}): {}?",
                old_models_label(cleanup_info).to_lowercase(),
                size(cleanup_info.bytes),
                cleanup_names(cleanup_info)
            );
            if !confirm(&question) {
                fail(
                    MigrateError {
                        message: "Cancelled. Old model files kept.".into(),
                        code: 1,
                    },
                    &cleanup_info.model,
                );
            }
        }
        let (model, bytes) = match migrate::cleanup(&paths, &status) {
            Ok(done) => done,
            Err(error) => fail(error, ""),
        };
        if args.json {
            print_status_json(&model_upgrade::status_for_config(config), &legacy)?;
        } else {
            println!("Removed {model} ({}).", size(bytes));
        }
        return Ok(());
    }

    if args.json {
        print_status_json(&status, &legacy)?;
        return Ok(());
    }
    print_summary(&status, &legacy);
    // In a terminal, offer the choices right away: the tray and TUI open one
    // for this. Scripts and pipes get the summary only.
    if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
        if let Some(next) = choose(&status) {
            return run(config, cli_config, next);
        }
    }
    Ok(())
}

/// Interactive menu after the summary. `None` means decide later.
fn choose(status: &UpgradeStatus) -> Option<MigrateArgs> {
    if status.offers.is_empty() && status.cleanup.is_none() {
        return None;
    }
    println!("\nWhat would you like to do?");
    for (index, offer) in status.offers.iter().enumerate() {
        let size = if offer.download_bytes > 0 {
            format!(", {} download", size(offer.download_bytes))
        } else {
            String::new()
        };
        println!("  {}) Switch to {}{size}", index + 1, offer.model);
    }
    if !status.offers.is_empty() {
        println!("  k) Keep {}", status.current.model);
    }
    if let Some(cleanup) = &status.cleanup {
        println!(
            "  c) Remove {} ({})",
            old_models_label(cleanup).to_lowercase(),
            size(cleanup.bytes)
        );
    }
    print!("  Enter) Decide later\n\nChoice: ");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer).ok()?;
    let answer = answer.trim().to_ascii_lowercase();
    let base = MigrateArgs {
        json: false,
        accept: None,
        profile: None,
        decline: None,
        cleanup: false,
        cleanup_binaries: false,
        elevate: false,
        // Choosing an offer from this menu is the confirmation.
        yes: true,
        json_progress: false,
    };
    match answer.as_str() {
        "k" if !status.offers.is_empty() => Some(MigrateArgs {
            decline: Some(String::new()),
            ..base
        }),
        "c" if status.cleanup.is_some() => Some(MigrateArgs {
            cleanup: true,
            ..base
        }),
        number => {
            let index = number.parse::<usize>().ok()?.checked_sub(1)?;
            let offer = status.offers.get(index)?;
            Some(MigrateArgs {
                accept: Some(offer.id.clone()),
                ..base
            })
        }
    }
}

/// "1 old model" / "5 old models" for the cleanup lines.
fn old_models_label(cleanup: &model_upgrade::Cleanup) -> String {
    match cleanup_count(cleanup) {
        1 => "1 old model".to_string(),
        n => format!("{n} old models"),
    }
}

fn cleanup_count(cleanup: &model_upgrade::Cleanup) -> usize {
    cleanup.models.len().max(1)
}

/// Older status objects carry only `model`; newer ones list every model.
fn cleanup_names(cleanup: &model_upgrade::Cleanup) -> String {
    if cleanup.models.is_empty() {
        cleanup.model.clone()
    } else {
        cleanup.models.join(", ")
    }
}
