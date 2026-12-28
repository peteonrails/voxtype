//! `voxtype setup first-run`: print the first-run state, or download the
//! recommended model and make it the local setup. The decisions live in
//! `voxtype::first_run`; this file resolves paths and prints.

use std::path::PathBuf;

use voxtype::config::Config;
use voxtype::first_run;
use voxtype::setup;

pub(crate) async fn run(
    config: &Config,
    cli_config: Option<PathBuf>,
    language: Option<&str>,
    json: bool,
    download: bool,
    json_progress: bool,
) -> anyhow::Result<()> {
    let status = first_run::status_for_language(config, language);
    if json {
        println!("{}", serde_json::to_string_pretty(&status)?);
        return Ok(());
    }
    let recommended = &status.recommended;
    if !download {
        if status.needs_choice {
            println!("Voxtype has no model and no cloud engine yet.\n");
        } else if status.local_model_ready {
            println!("The local model is on disk.");
        } else {
            println!("A cloud engine is set up; there is no local model.");
        }
        println!(
            "Recommended model: {} ({}){}",
            recommended.model,
            recommended.engine,
            if recommended.download_bytes > 0 {
                format!(", {:.0} MB", recommended.download_bytes as f64 / 1e6)
            } else {
                String::new()
            }
        );
        println!("  {}", recommended.reason);
        println!("\nDownload it:      voxtype setup first-run --download");
        println!("Use the cloud:    voxtype configure");
        return Ok(());
    }

    // Activation edits config.toml, so there has to be one.
    let path = super::config_set::resolve_config_path_for_write(cli_config)?;
    if !path.exists() {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let (content, portal_configured) =
            setup::maybe_apply_portal_driver_order(&voxtype::config::new_config_content()).await;
        std::fs::write(&path, content)?;
        if portal_configured && !json_progress {
            setup::print_info(
                "Configured [output] driver_order = [\"portal\"] (RemoteDesktop portal)",
            );
        }
    }
    if !json_progress {
        println!(
            "Downloading {} ({}): {}",
            recommended.model, recommended.engine, recommended.reason
        );
    }
    let result = setup::run_setup(
        config,
        true,
        Some(&recommended.model),
        json_progress,
        true,
        true,
    )
    .await;
    setup::progress::report_outcome(&recommended.model, &result);
    result?;
    if !json_progress {
        println!(
            "\n{} is the local setup now. A running daemon uses it for the next dictation.",
            recommended.model
        );
        println!(
            "Optional: run `voxtype setup calibrate` to test models with your voice (or skip to keep this default)."
        );
    }
    Ok(())
}
