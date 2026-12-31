//! Top-level `match cli.command` dispatch. Each arm calls into a sibling
//! submodule (or directly into a library crate) — the body of every long
//! subcommand handler lives in its own file.

use std::path::PathBuf;
#[cfg(target_os = "macos")]
use voxtype::menubar;
use voxtype::{config, daemon, setup, transcribe, Cli, Commands, ConfigAction, SetupAction};

use super::config_get::run_config_get;
use super::config_schema::run_config_schema;
use super::config_set::{
    run_config_set, run_config_unset, run_setup_osd, run_setup_osd_dismiss_offer,
    run_setup_osd_status, run_setup_osd_use_auto,
};
use super::config_show::show_config;
use super::dictate::{run_dictate, run_oneshot_record};
use super::info::run_info_command;
use super::learn::run_learn;
use super::meeting::run_meeting_command;
use super::osd::run_osd_command;
use super::record::send_record_command;
use super::stats::run_stats;
use super::status::run_status;
use super::transcribe_file::{transcribe_file, TranscribeOptions};
use super::updates::check_for_updates;

/// Check if running as root and warn for commands that don't need elevated privileges.
/// Returns true if running as root.
fn warn_if_root(command_name: &str) -> bool {
    // SAFETY: getuid() is always safe to call
    let is_root = unsafe { libc::getuid() } == 0;
    if is_root {
        eprintln!(
            "Warning: Running 'voxtype setup {}' as root is not recommended.",
            command_name
        );
        eprintln!("  - Models will download to /root/.local/share/voxtype/ instead of your user directory");
        eprintln!(
            "  - Config changes will apply to /root/.config/voxtype/ instead of your user config"
        );
        eprintln!("  - Cannot restart your user's voxtype daemon from root");
        eprintln!();
        eprintln!("Run without sudo: voxtype setup {}", command_name);
        eprintln!();
    }
    is_root
}

/// Dispatch the parsed subcommand. `top_level_model` is the clone of
/// `cli.model` captured before `apply_cli_overrides` consumed any of the
/// flags; `send_record_command` needs it so a subcommand-level `--model`
/// can still defer to the global flag.
pub(crate) async fn dispatch(
    cli: Cli,
    config_path: Option<PathBuf>,
    mut config: config::Config,
    top_level_model: Option<String>,
) -> anyhow::Result<()> {
    // On macOS, detect if launched as app bundle executable (no subcommand, binary inside .app)
    #[cfg(target_os = "macos")]
    let default_command = if cli.command.is_none() {
        let launched_from_app_bundle = std::env::current_exe()
            .ok()
            .and_then(|p| p.to_str().map(|s| s.contains(".app/Contents/MacOS/")))
            .unwrap_or(false);
        if launched_from_app_bundle {
            Commands::AppLaunch
        } else {
            Commands::Daemon
        }
    } else {
        Commands::Daemon // unused, cli.command is Some
    };
    #[cfg(not(target_os = "macos"))]
    let default_command = Commands::Daemon;

    if cli.oneshot && cli.command.is_none() {
        anyhow::bail!(
            "--oneshot requires a subcommand.\n  \
             Use: voxtype --oneshot record start|stop|toggle|cancel\n  \
             Or:  voxtype --oneshot status"
        );
    }

    // Capture advisor CLI override provenance before consuming cli.command.
    let advisor_cli_overrides = voxtype::advisor::CliOverrides::from_cli(&cli);
    let oneshot = cli.oneshot;

    // Run the appropriate command
    match cli.command.unwrap_or(default_command) {
        Commands::Daemon => {
            super::sigpipe::ignore_sigpipe();
            let mut daemon = daemon::Daemon::new(config, config_path);
            daemon.run().await?;
        }
        #[cfg(target_os = "macos")]
        Commands::Menubar => {
            let state_file = config
                .resolve_state_file()
                .ok_or_else(|| anyhow::anyhow!("state_file not configured"))?;
            menubar::run(state_file);
            // Note: menubar::run() never returns (runs macOS event loop)
        }
        #[cfg(target_os = "macos")]
        Commands::AppLaunch => {
            // Launched by Voxtype.app: start daemon in background, run menubar in foreground.
            // The binary must be the CFBundleExecutable (not exec'd from a wrapper script)
            // so macOS Control Center can register the status bar scene correctly.
            let logs_dir = dirs::home_dir()
                .map(|h| h.join("Library/Logs/voxtype"))
                .unwrap_or_else(|| std::path::PathBuf::from("/tmp/voxtype"));
            let _ = std::fs::create_dir_all(&logs_dir);

            // First-launch auto-setup: create config and download model if needed
            super::macos::first_launch_setup(&config).await;

            // Kill any existing daemon or standalone menubar instances (both CLI
            // `voxtype` and app-bundle `voxtype-bin`).
            let _ = std::process::Command::new("pkill")
                .args(["-9", "-f", "voxtype(-bin)? daemon"])
                .status();
            let _ = std::process::Command::new("pkill")
                .args(["-9", "-f", "voxtype(-bin)? menubar"])
                .status();

            // Wait briefly for killed processes to finish exiting and release
            // their kernel flock(2) locks before spawning the fresh daemon.
            let runtime_dir = config::Config::runtime_dir();
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
            while std::time::Instant::now() < deadline
                && voxtype::daemon_status::is_daemon_running()
            {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            let _ =
                voxtype::lock::remove_stale_if_unlocked(&runtime_dir.join("voxtype.lock"), None);
            let _ =
                voxtype::lock::remove_stale_if_unlocked(&runtime_dir.join("menubar.lock"), None);

            // Start daemon as a child process with logging, passing its handle
            // to the menubar loop so it is reaped cleanly on exit and never
            // left as a `<defunct>` zombie (#1316).
            let exe = std::env::current_exe()?;
            let stdout = std::fs::File::create(logs_dir.join("stdout.log"))?;
            let stderr = std::fs::File::create(logs_dir.join("stderr.log"))?;
            let daemon_child = std::process::Command::new(&exe)
                .arg("daemon")
                .stdout(stdout)
                .stderr(stderr)
                .spawn()?;

            // Run menubar in this process (keeps the app alive with menu bar icon)
            let state_file = config
                .resolve_state_file()
                .ok_or_else(|| anyhow::anyhow!("state_file not configured"))?;
            menubar::run_with_daemon(state_file, Some(daemon_child));
        }

        Commands::Transcribe {
            file,
            engine,
            raw,
            plain,
            output,
            format,
            result_json,
        } => {
            if let Some(engine_name) = engine {
                match engine_name.parse::<config::TranscriptionEngine>() {
                    Ok(e) => config.engine = e,
                    Err(_) => {
                        eprintln!(
                            "Error: Invalid engine '{}'. Valid options: {}",
                            engine_name,
                            voxtype::cli::engine_names_csv()
                        );
                        std::process::exit(1);
                    }
                }
            }
            let opts = TranscribeOptions {
                raw,
                plain,
                quiet: cli.quiet,
                output,
                format,
                result_json,
            };
            transcribe_file(&config, &file, &opts).await?;
        }

        Commands::Dictate { action } => {
            run_dictate(
                config,
                action,
                top_level_model.as_deref(),
                cli.language.as_deref(),
            )
            .await?;
        }

        Commands::TranscribeWorker {
            model,
            language,
            language_weights,
            translate,
            threads,
            initial_prompt,
        } => {
            // Internal command: run transcription worker process
            // This is spawned by the daemon when gpu_isolation is enabled.
            // Resolve any per-model [whisper.overrides] first so explicit
            // worker CLI flags still win while override values like
            // translate = false or initial_prompt = "" take effect over the
            // base [whisper] settings loaded from config.toml (#855).
            let target_model = model.as_deref().unwrap_or(config.whisper.model.as_str());
            let mut whisper_config = config.whisper.effective_for_model(target_model);
            if let Some(l) = language {
                // Parse comma-separated language string back to LanguageConfig
                whisper_config.language = config::LanguageConfig::from_comma_separated(&l);
            }
            if let Some(weights_raw) = language_weights {
                whisper_config.language_weights =
                    config::parse_language_weights(&weights_raw).map_err(anyhow::Error::msg)?;
            }
            if translate {
                whisper_config.translate = true;
            }
            if let Some(t) = threads {
                whisper_config.threads = Some(t);
            }
            if let Some(prompt) = initial_prompt {
                whisper_config.initial_prompt = Some(prompt);
            }
            transcribe::worker::run_worker(&whisper_config)?;
        }

        Commands::Setup {
            action,
            download,
            model,
            quiet,
            no_post_install,
            activate,
            progress_format,
        } => {
            // Set before any action runs: every download in this process reads
            // the format from here.
            let progress_format = setup::progress::ProgressFormat::parse(&progress_format)
                .ok_or_else(|| {
                    anyhow::anyhow!("Unknown --progress-format '{}'", progress_format)
                })?;
            setup::progress::set_format(progress_format);
            let json_progress = progress_format == setup::progress::ProgressFormat::Json;

            match action {
                Some(SetupAction::Check) => {
                    warn_if_root("check");
                    setup::run_checks(&config, config_path.as_deref()).await?;
                }
                Some(SetupAction::Systemd { uninstall, status }) => {
                    warn_if_root("systemd");
                    if status {
                        setup::systemd::status().await?;
                    } else if uninstall {
                        setup::systemd::uninstall().await?;
                    } else {
                        setup::systemd::install().await?;
                    }
                }
                #[cfg(target_os = "macos")]
                Some(SetupAction::Launchd { uninstall, status }) => {
                    if status {
                        setup::launchd::status().await?;
                    } else if uninstall {
                        setup::launchd::uninstall().await?;
                    } else {
                        setup::launchd::install().await?;
                    }
                }
                #[cfg(target_os = "macos")]
                Some(SetupAction::AppBundle { uninstall, status }) => {
                    if status {
                        setup::app_bundle::status().await?;
                    } else if uninstall {
                        setup::app_bundle::uninstall().await?;
                    } else {
                        setup::app_bundle::install().await?;
                    }
                }
                #[cfg(target_os = "macos")]
                Some(SetupAction::Hammerspoon {
                    install,
                    show,
                    hotkey,
                    toggle,
                }) => {
                    setup::hammerspoon::run(install, show, &hotkey, toggle).await?;
                }
                #[cfg(target_os = "macos")]
                Some(SetupAction::Macos) => {
                    setup::macos::run().await?;
                }
                Some(SetupAction::Waybar {
                    json,
                    css,
                    install,
                    uninstall,
                }) => {
                    warn_if_root("waybar");
                    if install {
                        setup::waybar::install()?;
                    } else if uninstall {
                        setup::waybar::uninstall()?;
                    } else if json {
                        println!("{}", setup::waybar::get_json_config());
                    } else if css {
                        println!("{}", setup::waybar::get_css_config());
                    } else {
                        setup::waybar::print_config();
                    }
                }
                Some(SetupAction::Dms {
                    install,
                    uninstall,
                    qml,
                }) => {
                    warn_if_root("dms");
                    if install {
                        setup::dms::install()?;
                    } else if uninstall {
                        setup::dms::uninstall()?;
                    } else if qml {
                        println!("{}", setup::dms::get_qml_config());
                    } else {
                        setup::dms::print_config();
                    }
                }
                Some(SetupAction::Omarchy {
                    status,
                    json,
                    replace,
                    remove,
                    restart_shell,
                    yes,
                    dismiss_copy,
                }) => {
                    if !json {
                        warn_if_root("omarchy");
                    }
                    setup::omarchy::run(setup::omarchy::CliArgs {
                        status,
                        json,
                        replace,
                        remove,
                        restart_shell,
                        yes,
                        dismiss_copy,
                    })?;
                }
                Some(SetupAction::Model { list, set, restart }) => {
                    warn_if_root("model");
                    if list {
                        setup::model::list_installed();
                    } else if let Some(model_name) = set {
                        setup::model::set_model(&model_name, restart).await?;
                    } else {
                        setup::model::interactive_select().await?;
                    }
                }
                Some(SetupAction::Gpu {
                    enable,
                    disable,
                    status,
                    retry,
                }) => {
                    if retry {
                        setup::gpu::retry()?;
                    } else if status {
                        setup::gpu::show_status(&config);
                    } else if enable {
                        setup::gpu::enable()?;
                    } else if disable {
                        setup::gpu::disable()?;
                    } else {
                        // Default: show status
                        setup::gpu::show_status(&config);
                    }
                }
                Some(SetupAction::Remote {
                    provider,
                    list,
                    status,
                    disable,
                }) => {
                    warn_if_root("remote");
                    if let Some(provider) = provider {
                        let path =
                            super::config_set::resolve_config_path_for_write(cli.config.clone())?;
                        setup::remote::enable(path, &provider)?;
                    } else if disable {
                        let path =
                            super::config_set::resolve_config_path_for_write(cli.config.clone())?;
                        setup::remote::disable(path)?;
                    } else if status {
                        setup::remote::show_status(&config);
                    } else {
                        let _ = list;
                        setup::remote::list();
                    }
                }
                Some(SetupAction::Npu {
                    enable,
                    disable,
                    status,
                }) => {
                    warn_if_root("npu");
                    if status {
                        setup::npu::show_status();
                    } else if enable {
                        setup::npu::enable()?;
                    } else if disable {
                        setup::npu::disable()?;
                    } else {
                        setup::npu::show_status();
                    }
                }
                Some(SetupAction::Variant { to }) => {
                    eprintln!(
                        "Note: `voxtype setup variant` is deprecated in voxtype 2.0 (single unified binary; ignoring `--to {to}`)."
                    );
                    let legacy =
                        setup::legacy_cleanup::inspect(&setup::legacy_cleanup::SystemPaths::live());
                    if legacy.is_empty() {
                        println!(
                            "Voxtype 2.0 runs as a single binary; no variant switching is needed."
                        );
                    } else {
                        println!(
                            "Found {} leftover 1.x binary/shim/systemd artifact(s).",
                            legacy.artifacts.len()
                        );
                        println!("Clean up with: voxtype setup migrate --cleanup-binaries");
                    }
                }
                Some(SetupAction::Onnx {
                    enable,
                    disable,
                    status,
                })
                | Some(SetupAction::Parakeet {
                    enable,
                    disable,
                    status,
                }) => {
                    warn_if_root("onnx");
                    eprintln!(
                        "Note: `voxtype setup onnx` / `parakeet` is deprecated in voxtype 2.0 (ONNX Runtime was removed in favor of native GGUF)."
                    );
                    if status {
                        setup::parakeet::show_status();
                    } else if enable {
                        setup::parakeet::enable()?;
                    } else if disable {
                        setup::parakeet::disable()?;
                    } else {
                        setup::parakeet::show_status();
                    }
                }
                Some(SetupAction::Compositor { compositor_type }) => {
                    warn_if_root("compositor");
                    setup::compositor::run(&compositor_type).await?;
                }
                #[cfg(target_os = "linux")]
                Some(SetupAction::Icons { uninstall }) => {
                    if uninstall {
                        setup::icons::uninstall()?;
                    } else {
                        setup::icons::install()?;
                    }
                }
                Some(SetupAction::FirstRun {
                    language,
                    json,
                    download,
                    progress_format: first_run_progress,
                }) => {
                    warn_if_root("first-run");
                    let json_progress =
                        json_progress || first_run_progress.as_deref() == Some("json");
                    if json_progress {
                        setup::progress::set_format(setup::progress::ProgressFormat::Json);
                    }
                    super::first_run::run(
                        &config,
                        cli.config.clone(),
                        language.as_deref(),
                        json,
                        download,
                        json_progress,
                    )
                    .await?;
                }
                Some(SetupAction::Calibrate {
                    json,
                    phrases,
                    candidates,
                    dry_run,
                    yes,
                    keep_recordings,
                    allow_download,
                    max_candidates,
                    timeout_secs,
                }) => {
                    if !json {
                        warn_if_root("calibrate");
                    }
                    super::calibrate::run(
                        &config,
                        cli.config.clone(),
                        super::calibrate::CalibrateArgs {
                            json,
                            phrases,
                            candidates,
                            dry_run,
                            yes,
                            keep_recordings,
                            allow_download,
                            max_candidates,
                            timeout_secs,
                        },
                    )
                    .await?;
                }
                Some(SetupAction::Migrate {
                    json,
                    accept,
                    profile,
                    decline,
                    cleanup,
                    cleanup_binaries,
                    elevate,
                    yes,
                    progress_format: migrate_progress,
                }) => {
                    if !json {
                        warn_if_root("migrate");
                    }
                    let json_progress =
                        json_progress || migrate_progress.as_deref() == Some("json");
                    if json_progress {
                        setup::progress::set_format(setup::progress::ProgressFormat::Json);
                    }
                    super::migrate::run(
                        &config,
                        cli.config.clone(),
                        super::migrate::MigrateArgs {
                            json,
                            accept,
                            profile,
                            decline,
                            cleanup,
                            cleanup_binaries,
                            elevate,
                            yes,
                            json_progress,
                        },
                    )?;
                }
                Some(SetupAction::Skill {
                    status,
                    json,
                    remove,
                    force,
                    target,
                }) => {
                    if !json {
                        warn_if_root("skill");
                    }
                    setup::skill::run(setup::skill::CliArgs {
                        status,
                        json,
                        remove,
                        force,
                        target,
                    })?;
                }
                Some(SetupAction::BrowserExtension {
                    install: _,
                    status,
                    json,
                    uninstall,
                    browser,
                }) => {
                    if !json {
                        warn_if_root("browser-extension");
                    }
                    let action = if status {
                        setup::browser_extension::Action::Status
                    } else if uninstall {
                        setup::browser_extension::Action::Uninstall
                    } else {
                        setup::browser_extension::Action::Install
                    };
                    setup::browser_extension::run(
                        action,
                        browser.as_deref(),
                        json,
                        voxtype::meeting::speaker_names::events_path_from(
                            &config.meeting.speaker_events_path,
                        ),
                    )?;
                }
                Some(SetupAction::Vad { status }) => {
                    warn_if_root("vad");
                    if status {
                        setup::vad::show_status();
                    } else {
                        setup::vad::download_model()?;
                    }
                }
                Some(SetupAction::Lard {
                    source,
                    url,
                    status,
                }) => {
                    warn_if_root("lard");
                    setup::lard::setup(source.as_deref(), url.as_deref(), status, &config)?;
                }
                Some(SetupAction::Punctuation { status }) => {
                    warn_if_root("punctuation");
                    if status {
                        setup::punctuation::show_status();
                    } else {
                        setup::punctuation::download_model()?;
                    }
                }
                Some(SetupAction::Osd {
                    recipe,
                    list,
                    dry_run,
                    status,
                    json,
                    use_auto,
                    dismiss_offer,
                }) => {
                    warn_if_root("osd");
                    if status {
                        run_setup_osd_status(&config, json)?;
                    } else if use_auto {
                        run_setup_osd_use_auto(cli.config.clone())?;
                    } else if dismiss_offer {
                        run_setup_osd_dismiss_offer()?;
                    } else {
                        run_setup_osd(cli.config.clone(), recipe, list, dry_run)?;
                    }
                }
                Some(SetupAction::Quickshell {
                    target,
                    source,
                    force,
                    print_bindings,
                    bridge,
                    bridge_target,
                    skip_bridge,
                }) => {
                    warn_if_root("quickshell");
                    setup::quickshell::run(
                        target,
                        source,
                        force,
                        print_bindings,
                        bridge,
                        bridge_target,
                        skip_bridge,
                    )?;
                }
                None => {
                    // Default: run setup (non-blocking)
                    warn_if_root("");
                    // In JSON mode stdout carries events only, so the human
                    // status lines are suppressed the same way --quiet does it.
                    let result = setup::run_setup(
                        &config,
                        download,
                        model.as_deref(),
                        quiet || json_progress,
                        no_post_install,
                        activate,
                    )
                    .await;
                    // The model run_setup acted on: the override when given,
                    // otherwise the whisper model it falls back to.
                    let acted_on = model.as_deref().unwrap_or(&config.whisper.model);
                    setup::progress::report_outcome(acted_on, &result);
                    result?;
                }
            }
        }

        Commands::Keys { action } => {
            super::keys::run(&config, action)?;
        }

        Commands::Config { action } => match action {
            None => show_config(&config).await?,
            Some(ConfigAction::SelectModel {
                engine,
                model,
                language,
                keep_source,
            }) => {
                let path = super::config_set::resolve_config_path_for_write(cli.config.clone())?;
                match voxtype::config_set::select_model(
                    path,
                    &engine,
                    &model,
                    language.as_deref(),
                    keep_source,
                ) {
                    Ok(path) => println!(
                        "Selected {engine} / {model} in {}. Restart separately to apply.",
                        path.display()
                    ),
                    Err(error) => {
                        eprintln!("error: {error}");
                        std::process::exit(error.exit_code());
                    }
                }
            }
            Some(ConfigAction::ValidateSelection { require_idle }) => {
                voxtype::model_selection::validate_config_backend(&config)
                    .map_err(anyhow::Error::msg)?;
                voxtype::model_selection::validate_ready(config.engine.name(), config.model_name())
                    .map_err(anyhow::Error::msg)?;
                voxtype::model_selection::validate_gguf_backend(&config)
                    .map_err(anyhow::Error::msg)?;
                if require_idle {
                    voxtype::model_selection::validate_idle_for_restart(&config)
                        .map_err(anyhow::Error::msg)?;
                }
                println!("Engine/model selection is compatible and installed");
            }
            Some(ConfigAction::Set {
                key,
                value,
                stdin,
                json,
            }) => {
                let value = if stdin {
                    let mut buf = String::new();
                    std::io::Read::read_to_string(&mut std::io::stdin(), &mut buf)?;
                    buf.trim_end_matches(&['\r', '\n'][..]).to_string()
                } else {
                    value.unwrap_or_default()
                };
                run_config_set(cli.config.clone(), &key, &value, json)?;
            }
            Some(ConfigAction::Unset { key, json }) => {
                run_config_unset(cli.config.clone(), &key, json)?;
            }
            Some(ConfigAction::RenameProfile { old, new, json }) => {
                let path = super::config_set::resolve_config_path_for_write(cli.config.clone())?;
                match voxtype::config_set::rename_profile(path, &old, &new) {
                    Ok(path) if json => println!(
                        "{}",
                        serde_json::json!({ "old": old, "new": new, "path": path.display().to_string() })
                    ),
                    Ok(path) => println!("Renamed profile {old} to {new} in {}", path.display()),
                    Err(error) => {
                        eprintln!("error: {error}");
                        std::process::exit(error.exit_code());
                    }
                }
            }
            Some(ConfigAction::Get { key, json }) => {
                run_config_get(cli.config.clone(), &config, key, json)?;
            }
            Some(ConfigAction::Schema { json }) => {
                run_config_schema(cli.config.clone(), &config, json)?;
            }
        },

        Commands::Info { action } => {
            run_info_command(action, &config)?;
        }

        Commands::Osd { action } => {
            run_osd_command(action, &config).await?;
        }

        Commands::Configure {
            force_package_mode,
            probe_audio_devices,
        } => {
            if probe_audio_devices {
                voxtype::tui::probe_audio_devices();
            } else {
                // Carries the -c/--config path so the TUI edits the file the
                // user named (#595) while keeping the out-of-process device
                // probe that keeps the Audio section responsive (#541).
                voxtype::tui::run(force_package_mode, cli.config.clone())?;
            }
        }

        Commands::Settings { section, setup } => {
            super::settings::run(cli.config.clone(), section, setup).await?;
        }

        Commands::Status {
            follow,
            format,
            extended,
            icon_theme,
        } => {
            if oneshot {
                run_dictate(
                    config,
                    voxtype::DictateAction::Status {
                        json: format.eq_ignore_ascii_case("json"),
                    },
                    top_level_model.as_deref(),
                    cli.language.as_deref(),
                )
                .await?;
            } else {
                run_status(&config, follow, &format, extended, icon_theme).await?;
            }
        }

        Commands::Stats { lines, format } => {
            run_stats(&config, lines, &format).await?;
        }

        Commands::Record { action } => {
            if oneshot {
                run_oneshot_record(
                    config,
                    action,
                    top_level_model.as_deref(),
                    cli.language.as_deref(),
                )
                .await?;
            } else {
                send_record_command(
                    &config,
                    action,
                    top_level_model.as_deref(),
                    cli.language.as_deref(),
                )?;
            }
        }

        Commands::Meeting {
            action: voxtype::MeetingAction::Suggest { dry_run, watch },
        } => {
            super::meeting::run_meeting_suggest(&config, cli.config.clone(), dry_run, watch)
                .await?;
        }

        Commands::Meeting { action } => {
            run_meeting_command(&config, action).await?;
        }

        Commands::PasteLast { delay_ms } => {
            let result = if config.history.enabled {
                super::history::run(
                    &config,
                    cli.config.clone(),
                    voxtype::HistoryAction::Paste {
                        id: "last".to_string(),
                        delay_ms,
                    },
                    false,
                )
                .await
            } else {
                Err(anyhow::anyhow!(
                    "Paste last needs history, which is off. Turn it on with: voxtype history enable"
                ))
            };
            if let Err(error) = result {
                // A keybinding has no terminal, so say it where it will be seen.
                voxtype::notification::send("Voxtype", &error.to_string()).await;
                return Err(error);
            }
        }

        Commands::History {
            action,
            json,
            limit,
            failed,
        } => {
            super::history::run(
                &config,
                cli.config.clone(),
                action.unwrap_or(voxtype::HistoryAction::List { limit, failed }),
                json,
            )
            .await?;
        }

        Commands::Cloud { action } => {
            super::cloud::run(action, &config, cli.config.clone()).await?;
        }

        Commands::Doctor { json } => {
            if setup::doctor::run_cli(&config, config_path.as_deref(), json).await {
                std::process::exit(1);
            }
        }

        Commands::Advise {
            action,
            json,
            show_dismissed,
        } => {
            super::advise::run_advise(
                action,
                json,
                show_dismissed,
                &advisor_cli_overrides,
                &config,
                config_path,
                cli.config.clone(),
            )?;
        }

        Commands::Learn {
            from_selection: _,
            from_clipboard,
            from_stdin,
        } => {
            run_learn(cli.config.clone(), from_clipboard, from_stdin).await?;
        }

        Commands::CheckUpdate => {
            check_for_updates().await?;
        }
    }

    Ok(())
}

#[cfg(all(test, unix))]
mod sigpipe_tests {
    use super::*;
    use clap::Parser;
    use std::io::Write;
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Child, Command, ExitStatus, Stdio};
    use std::time::{Duration, Instant};

    const HELPER: &str = "app::dispatch::sigpipe_tests::broken_pipe_helper";
    const MODE: &str = "VOXTYPE_SIGPIPE_TEST_MODE";

    struct ChildGuard(Child);

    impl Drop for ChildGuard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn wait(child: &mut Child) -> ExitStatus {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < deadline, "SIGPIPE subprocess timed out");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn run_helper(mode: &str) -> ExitStatus {
        let private = tempfile::tempdir().unwrap();
        let blocked_runtime = private.path().join("not-a-directory");
        std::fs::write(&blocked_runtime, b"private startup failure fixture").unwrap();
        let mut child = ChildGuard(
            Command::new(std::env::current_exe().unwrap())
                .args(["--exact", HELPER, "--nocapture"])
                .env(MODE, mode)
                .env("XDG_RUNTIME_DIR", blocked_runtime)
                .stdin(Stdio::null())
                .spawn()
                .unwrap(),
        );
        wait(&mut child.0)
    }

    #[test]
    fn daemon_broken_pipe_returns_epipe() {
        for mode in ["daemon", "implicit-daemon"] {
            let status = run_helper(mode);
            assert!(status.success(), "{mode}: {status}");
        }
    }

    #[test]
    fn default_disposition_still_terminates_on_sigpipe() {
        assert_eq!(run_helper("default").signal(), Some(libc::SIGPIPE));
    }

    // Reexecuted in a separate process: never change the harness's signals
    // or environment. Waiting for true makes the missing reader deterministic.
    #[tokio::test]
    async fn broken_pipe_helper() {
        let Ok(mode) = std::env::var(MODE) else {
            return;
        };
        super::super::sigpipe::reset_sigpipe();
        if mode != "default" {
            let args = if mode == "daemon" {
                vec!["voxtype", "daemon"]
            } else {
                assert_eq!(mode, "implicit-daemon");
                vec!["voxtype"]
            };
            // Fail at the instance-lock boundary, before any device, model,
            // output or service is opened, but after real command dispatch.
            let error = dispatch(Cli::parse_from(args), None, config::Config::default(), None)
                .await
                .unwrap_err();
            assert!(error
                .to_string()
                .contains("Failed to create runtime directory"));
        }
        if mode != "default" {
            // Rust must restore SIG_DFL before exec even when the daemon
            // ignores SIGPIPE. A shell inherits ignored signals across exec.
            let mut exec_child = ChildGuard(
                Command::new("sh")
                    .args(["-c", "kill -PIPE $$; exit 99"])
                    .spawn()
                    .unwrap(),
            );
            assert_eq!(wait(&mut exec_child.0).signal(), Some(libc::SIGPIPE));
        }
        let mut reader = ChildGuard(
            Command::new("true")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let mut stdin = reader.0.stdin.take().unwrap();
        assert!(wait(&mut reader.0).success());
        let error = stdin.write_all(b"dictation").unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);
        assert_eq!(error.raw_os_error(), Some(libc::EPIPE));
        assert_ne!(mode, "default", "negative control did not raise SIGPIPE");
    }
}
