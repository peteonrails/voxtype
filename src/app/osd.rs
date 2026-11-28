//! `voxtype osd <subcommand>`: on-screen display utilities.

use std::time::Duration;

use anyhow::Context;
use voxtype::config::Config;
use voxtype::osd::frontend::{effective_configured, SystemProbe};
use voxtype::osd::preview::{self, FrontendLaunch, PreviewExit, PreviewOverrides, PreviewSession};
use voxtype::osd::preview_lock::{self, PreviewLease, PreviewPaths};
use voxtype::osd::probe;
use voxtype::{cli, OsdAction};

/// How often a running sample checks that it should still be on screen.
const WATCH_INTERVAL: Duration = Duration::from_millis(200);

/// Dispatch `voxtype osd <subcommand>`. `config` is the resolved
/// configuration; it is only read, to seed the preview with the user's
/// current `[osd]` settings.
pub(crate) async fn run_osd_command(action: OsdAction, config: &Config) -> anyhow::Result<()> {
    match action {
        OsdAction::Preview {
            style,
            frontend,
            layout,
            position,
            palette,
            width_px,
            height_px,
            margin_px,
            opacity,
            gain,
            duration,
            stop,
            probe: run_probe,
            json,
        } => {
            if stop {
                if preview_lock::stop(&PreviewPaths::discover()).await? {
                    println!("OSD preview stopped.");
                } else {
                    println!("No OSD preview is running.");
                }
                return Ok(());
            }
            let frontend = preview::parse_frontend(frontend.as_deref())?;
            if run_probe {
                let configured =
                    frontend.unwrap_or_else(|| effective_configured(config.osd.frontend));
                let report = probe::probe(&probe::Environment::detect(), configured);
                if json {
                    println!("{}", serde_json::to_string_pretty(&report)?);
                } else {
                    print!("{}", probe::format_text(&report));
                }
                return Ok(());
            }
            let overrides = PreviewOverrides {
                frontend,
                layout: preview::parse_choice("layout", layout.as_deref(), cli::OSD_LAYOUTS)?,
                position: preview::parse_choice(
                    "position",
                    position.as_deref(),
                    cli::OSD_POSITIONS,
                )?,
                palette: preview::parse_choice("palette", palette.as_deref(), cli::OSD_PALETTES)?,
                style,
                width_px,
                height_px,
                margin_px,
                opacity,
                gain,
            };
            let duration = match duration {
                0.0 => None,
                secs if secs.is_finite() && secs > 0.0 => Some(Duration::from_secs_f32(secs)),
                _ => anyhow::bail!("invalid --duration: must be 0 or more seconds"),
            };
            run_preview(config, &overrides, duration).await
        }
    }
}

async fn run_preview(
    config: &Config,
    overrides: &PreviewOverrides,
    duration: Option<Duration>,
) -> anyhow::Result<()> {
    let state_file = config.resolve_state_file();
    if let Some(state) = preview_lock::busy_state(state_file.as_deref()) {
        anyhow::bail!(
            "cannot show an OSD sample while Voxtype is {state}; try again when dictation finishes"
        );
    }

    let mut osd = config.osd.clone();
    if overrides.frontend.is_none() {
        osd.frontend = effective_configured(osd.frontend);
    }
    if let Some(style) = overrides.style_set_aside_by_layout(&osd) {
        eprintln!(
            "Previewing the layout with the built-in style: your style \"{style}\" sets its own \
             layout. Pass a style name to preview a style instead."
        );
    }
    overrides.apply(&mut osd)?;
    let (frontend, program) = preview::resolve_frontend(osd.frontend, &SystemProbe)?;
    osd.frontend = frontend;

    // Replaces a sample already on screen. Held until this one is gone.
    let _lease = PreviewLease::acquire(&PreviewPaths::discover()).await?;

    let (session, listener) = PreviewSession::prepare(&osd)?;
    let launch = FrontendLaunch::new(osd.frontend, program, &session);

    eprintln!(
        "Previewing the {} OSD with a synthetic waveform. No recording is started and \
         your config is not changed. Stop it with Ctrl-C or `voxtype osd preview --stop`.",
        osd.frontend.as_str()
    );

    let exit = preview::run_preview(&launch, listener, duration, stop_requested(state_file))
        .await
        .context("OSD preview failed")?;
    if let PreviewExit::FrontendExited(status) = exit {
        if !status.success() {
            anyhow::bail!(
                "the OSD frontend exited with {status}. Run `voxtype osd preview --probe` to \
                 check what this system supports, or try --frontend gtk4."
            );
        }
    }
    Ok(())
}

/// Completes when the sample should close: Ctrl-C or SIGTERM (which is how
/// a newer sample or `--stop` replaces this one), the program that started
/// the preview exiting, or the daemon starting a dictation, whose real OSD
/// must not be covered by a sample.
async fn stop_requested(state_file: Option<std::path::PathBuf>) {
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate()).ok();
    // SAFETY: getppid has no preconditions.
    let parent = unsafe { libc::getppid() };
    let mut tick = tokio::time::interval(WATCH_INTERVAL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => return,
            _ = async {
                match term.as_mut() {
                    Some(t) => { t.recv().await; }
                    None => std::future::pending::<()>().await,
                }
            } => return,
            _ = tick.tick() => {
                // Reparented: the settings app or shell that started this
                // preview has gone away.
                // SAFETY: as above.
                if parent > 1 && unsafe { libc::getppid() } != parent {
                    return;
                }
                if let Some(state) = preview_lock::busy_state(state_file.as_deref()) {
                    eprintln!("Closing the OSD sample: Voxtype is {state}.");
                    return;
                }
            }
        }
    }
}
