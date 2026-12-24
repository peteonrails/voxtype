//! `voxtype settings`: the graphical settings for this desktop.
//!
//! The Omarchy Settings panel when the shell answers, else the GTK4
//! settings window, else `voxtype configure` in this terminal. All three
//! render the same config schema.
use std::ffi::OsStr;
use std::io::IsTerminal;
use std::path::PathBuf;

use anyhow::Context;

pub(crate) async fn run(
    config_path: Option<PathBuf>,
    section: Option<String>,
    setup: Option<String>,
) -> anyhow::Result<()> {
    // Resolve before any GUI hand-off, which may reach a process running
    // in another directory.
    let config_path = config_path
        .as_ref()
        .map(std::path::absolute)
        .transpose()
        .context("Could not resolve the configuration path")?;
    // The panel always edits the default config, so a --config file goes to
    // the window or the terminal.
    if config_path.is_none() && open_panel(section.as_deref(), setup.as_deref()).await {
        println!("Opened the Settings panel.");
        return Ok(());
    }
    use voxtype::meeting::view::frontend::settings_window_command;
    use voxtype::osd::frontend::SystemProbe;
    if let Some(mut command) = settings_window_command(
        &SystemProbe,
        config_path.as_deref(),
        section.as_deref(),
        setup.as_deref(),
    ) {
        command
            .spawn()
            .context("Could not open the settings window")?;
        println!("Opened the settings window.");
        return Ok(());
    }
    if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
        return voxtype::tui::run(false, config_path);
    }
    anyhow::bail!(
        "No settings window is available here. Install the GTK4 window package \
         (voxtype-meetings-gtk4), or run `voxtype configure` in a terminal."
    )
}

async fn open_panel(section: Option<&str>, setup: Option<&str>) -> bool {
    let shell = which::which("omarchy-shell").ok().or_else(|| {
        let path = PathBuf::from("/usr/share/omarchy/bin/omarchy-shell");
        path.is_file().then_some(path)
    });
    let Some(shell) = shell else {
        return false;
    };
    let target = OsStr::new("io.voxtype.settings");
    // The panel's `setup` verb opens it on a setup; a panel from before the
    // verb gets its Engine section, where the setups live.
    if let Some(setup) = setup {
        let args = [target, OsStr::new("setup"), OsStr::new(setup)];
        if super::history::ipc_ok(&shell, &args).await {
            return true;
        }
    }
    let section = section.or(setup.map(|_| "Engine"));
    let mut args = vec![target];
    match section {
        Some(name) => args.extend([OsStr::new("section"), OsStr::new(name)]),
        None => args.push(OsStr::new("open")),
    }
    super::history::ipc_ok(&shell, &args).await
}
