//! Systemd user service management for voxtype

use super::{
    get_voxtype_service_path, print_failure, print_info, print_success, print_warning,
    DisplayServer,
};
use std::path::{Path, PathBuf};
use tokio::process::Command;

const SERVICE_NAME: &str = "voxtype.service";

/// Get the systemd user service directory
fn service_dir() -> PathBuf {
    directories::BaseDirs::new()
        .map(|d| d.config_dir().join("systemd/user"))
        .unwrap_or_else(|| PathBuf::from("~/.config/systemd/user"))
}

/// Get the path to the voxtype service file
fn service_path() -> PathBuf {
    service_dir().join(SERVICE_NAME)
}

/// Return the 2.0 single-binary systemd user unit content.
pub fn service_file_content() -> String {
    generate_service_file()
}

/// Generate the systemd service file content
fn generate_service_file() -> String {
    let voxtype_path = get_voxtype_service_path();
    generate_service_file_for(&voxtype_path)
}

fn generate_service_file_for(voxtype_path: &str) -> String {
    format!(
        r#"[Unit]
Description=Voxtype push-to-talk voice-to-text daemon
Documentation=https://voxtype.io
PartOf=graphical-session.target
After=graphical-session.target
# Never give up restarting: the quick first restart would otherwise hit
# the default start limit while something at login is still not ready.
StartLimitIntervalSec=0

[Service]
Type=simple
ExecStart={voxtype_path} daemon
Restart=on-failure
# Restart within a second, so a meeting interrupted by a crash loses
# little audio, then back off up to 30s. RestartSteps and
# RestartMaxDelaySec need systemd 254 or later; older versions log
# "Unknown key name" for them and keep retrying every second.
RestartSec=1
RestartSteps=5
RestartMaxDelaySec=30
RuntimeDirectory=voxtype
RuntimeDirectoryMode=0700
# Keep gpu-inflight across automatic restarts so GPU crash quarantine can
# detect a driver crash on the next start (#1294).
RuntimeDirectoryPreserve=restart
UMask=0077
LimitRTPRIO=0

# Ensure we have access to the display
Environment=XDG_RUNTIME_DIR=%t
# Dictation capture does not need realtime scheduling; avoiding rtkit prevents
# RLIMIT_RTTIME SIGKILLs under memory pressure (#635).
Environment=DISABLE_RTKIT=1

[Install]
WantedBy=graphical-session.target
"#
    )
}

/// Parse `/sys/fs/selinux/enforce` (when readable) or `getenforce` stdout.
pub fn parse_selinux_enforce(sysfs: Option<&str>, getenforce_stdout: Option<&str>) -> bool {
    if let Some(val) = sysfs {
        return val.trim() == "1";
    }
    getenforce_stdout.is_some_and(|out| out.trim().eq_ignore_ascii_case("enforcing"))
}

/// Whether SELinux is currently enforcing on this host.
pub fn is_selinux_enforcing() -> bool {
    if let Ok(val) = std::fs::read_to_string("/sys/fs/selinux/enforce") {
        return parse_selinux_enforce(Some(&val), None);
    }
    let getenforce = std::process::Command::new("getenforce")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    parse_selinux_enforce(None, getenforce.as_deref())
}

pub(crate) fn has_appimage_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("appimage"))
}

pub(crate) fn path_in_dir(path: &Path, dir: &Path) -> bool {
    if path.starts_with(dir) {
        return true;
    }
    if let (Ok(canon_path), Ok(canon_dir)) = (path.canonicalize(), dir.canonicalize()) {
        return canon_path.starts_with(canon_dir);
    }
    false
}

/// Whether `exec_path` is an AppImage sitting outside `~/.local/bin` (and
/// outside `$XDG_BIN_HOME` if set), where SELinux blocks `systemd --user`
/// execution with `203/EXEC`.
pub fn appimage_outside_local_bin(
    exec_path: &Path,
    is_appimage: bool,
    home: Option<&Path>,
    xdg_bin_home: Option<&Path>,
) -> bool {
    if !is_appimage {
        return false;
    }
    if let Some(home_dir) = home {
        if path_in_dir(exec_path, &home_dir.join(".local/bin")) {
            return false;
        }
    }
    if let Some(bin_dir) = xdg_bin_home.filter(|p| !p.as_os_str().is_empty()) {
        if path_in_dir(exec_path, bin_dir) {
            return false;
        }
    }
    true
}

/// Parse the executable path from a systemd unit file's `ExecStart=` line.
pub fn parse_systemd_exec_start(unit_contents: &str) -> Option<PathBuf> {
    for line in unit_contents.lines() {
        let Some(rest) = line.trim().strip_prefix("ExecStart=") else {
            continue;
        };
        let rest = rest.trim().trim_start_matches(['@', '-', ':', '+', '!']);
        if rest.is_empty() {
            return None;
        }
        let token = if let Some(after_quote) = rest.strip_prefix('"') {
            after_quote.split('"').next()?
        } else {
            rest.split_whitespace().next()?
        };
        if !token.is_empty() {
            return Some(PathBuf::from(token));
        }
    }
    None
}

/// Inspect the installed `voxtype.service` unit (if any) for its `ExecStart=`
/// binary path.
pub fn installed_service_exec_start() -> Option<PathBuf> {
    let contents = std::fs::read_to_string(service_path()).ok()?;
    parse_systemd_exec_start(&contents)
}

pub(crate) fn should_recommend_portal(
    display: DisplayServer,
    compositor_supports_wtype: bool,
    has_cli_typer: bool,
    config: &crate::config::Config,
) -> bool {
    if display != DisplayServer::Wayland || compositor_supports_wtype || has_cli_typer {
        return false;
    }
    #[cfg(feature = "portal")]
    {
        !config
            .output
            .driver_order
            .as_deref()
            .is_some_and(|order| order.contains(&crate::config::OutputDriver::Portal))
    }
    #[cfg(not(feature = "portal"))]
    {
        let _ = config;
        false
    }
}

/// Install the systemd user service
pub async fn install() -> anyhow::Result<()> {
    println!("Installing voxtype systemd service...\n");

    let service_dir = service_dir();
    let service_path = service_path();
    let voxtype_path_str = get_voxtype_service_path();
    let voxtype_path = PathBuf::from(&voxtype_path_str);
    let selinux_enforcing = is_selinux_enforcing();
    let is_appimage = super::is_running_in_own_appimage() || has_appimage_extension(&voxtype_path);
    let home = directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf());
    let xdg_bin_home = std::env::var_os("XDG_BIN_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let outside_local_bin = appimage_outside_local_bin(
        &voxtype_path,
        is_appimage,
        home.as_deref(),
        xdg_bin_home.as_deref(),
    );

    if outside_local_bin {
        let prefix = if selinux_enforcing {
            "SELinux is enforcing and AppImage is outside ~/.local/bin; systemd --user may fail with 203/EXEC"
        } else {
            "AppImage is outside ~/.local/bin; on SELinux hosts systemd --user fails with 203/EXEC"
        };
        print_warning(prefix);
        println!(
            "    Move it to ~/.local/bin and restore its SELinux label:\n      \
             mkdir -p ~/.local/bin && mv {} ~/.local/bin/voxtype.AppImage\n      \
             restorecon -v ~/.local/bin/voxtype.AppImage\n      \
             voxtype setup systemd",
            voxtype_path.display()
        );
    }

    if selinux_enforcing {
        if let Ok(output) = Command::new("restorecon").arg(&voxtype_path).output().await {
            if output.status.success() {
                print_info(&format!(
                    "Restored SELinux file context on {}",
                    voxtype_path.display()
                ));
            }
        }
    }

    // Create directory if needed
    std::fs::create_dir_all(&service_dir)?;
    print_success(&format!("Service directory: {:?}", service_dir));

    // Write service file
    let content = generate_service_file();
    std::fs::write(&service_path, &content)?;
    print_success(&format!("Created: {:?}", service_path));

    // Reload systemd
    println!("\nReloading systemd...");
    let reload = Command::new("systemctl")
        .args(["--user", "daemon-reload"])
        .status()
        .await?;

    if reload.success() {
        print_success("Systemd daemon reloaded");
    } else {
        print_failure("Failed to reload systemd daemon");
        return Ok(());
    }

    // Enable the service
    println!("\nEnabling service...");
    let enable = Command::new("systemctl")
        .args(["--user", "enable", SERVICE_NAME])
        .status()
        .await?;

    if enable.success() {
        print_success("Service enabled (will start on login)");
    } else {
        print_failure("Failed to enable service");
    }

    // Start the service
    println!("\nStarting service...");
    let start = Command::new("systemctl")
        .args(["--user", "start", SERVICE_NAME])
        .status()
        .await?;

    if start.success() {
        print_success("Service started");
    } else {
        print_failure("Failed to start service");
        println!("    Check logs with: journalctl --user -u voxtype");
        if selinux_enforcing || outside_local_bin {
            if outside_local_bin {
                println!(
                    "    If logs show status=203/EXEC (SELinux), move the AppImage to ~/.local/bin:\n      \
                     mkdir -p ~/.local/bin && mv {} ~/.local/bin/voxtype.AppImage && \
                     restorecon -v ~/.local/bin/voxtype.AppImage && voxtype setup systemd",
                    voxtype_path.display()
                );
            } else {
                println!(
                    "    If logs show status=203/EXEC (SELinux), restore its context:\n      \
                     restorecon -v {} && systemctl --user restart voxtype",
                    voxtype_path.display()
                );
            }
        }
    }

    // The unit inherits its display from the user manager. If the compositor
    // never imported WAYLAND_DISPLAY/DISPLAY there, the daemon can't type.
    if let Ok(env) = Command::new("systemctl")
        .args(["--user", "show-environment"])
        .output()
        .await
    {
        if env.status.success() && manager_env_lacks_display(&String::from_utf8_lossy(&env.stdout))
        {
            print_failure("The systemd user manager has no WAYLAND_DISPLAY or DISPLAY");
            println!("    voxtype will not be able to type or copy text. Fix it now with:");
            println!(
                "      systemctl --user import-environment WAYLAND_DISPLAY DISPLAY && systemctl --user restart voxtype"
            );
            println!("    and make it permanent by running the import when your compositor starts");
            println!(
                "    (Hyprland: exec-once = systemctl --user import-environment WAYLAND_DISPLAY DISPLAY)"
            );
        }
    }

    if let Ok(config) =
        crate::config::load_config(crate::config::Config::path_override().as_deref())
    {
        let has_cli_typer = ["eitype", "dotool", "ydotool", "kwtype", "kwin-type"]
            .iter()
            .any(|tool| which::which(tool).is_ok());
        if should_recommend_portal(
            super::detect_display_server(),
            super::compositor_supports_virtual_keyboard(),
            has_cli_typer,
            &config,
        ) {
            println!();
            print_info(
                "GNOME/KDE Wayland detected with no CLI typers installed; \
                 enable the RemoteDesktop portal for typing:",
            );
            println!("      voxtype config set output.driver_order \"portal\"");
            println!("    (or set [output] driver_order = [\"portal\"] in config.toml)");
        }
    }

    // Show status
    println!("\n---");
    println!("Service installed successfully!\n");
    println!("Useful commands:");
    println!("  systemctl --user status voxtype   # Check status");
    println!("  systemctl --user restart voxtype  # Restart");
    println!("  systemctl --user stop voxtype     # Stop");
    println!("  journalctl --user -u voxtype -f   # View logs");

    Ok(())
}

/// Uninstall the systemd user service
pub async fn uninstall() -> anyhow::Result<()> {
    println!("Uninstalling voxtype systemd service...\n");

    let service_path = service_path();

    // Stop the service if running
    println!("Stopping service...");
    let _ = Command::new("systemctl")
        .args(["--user", "stop", SERVICE_NAME])
        .status()
        .await;
    print_success("Service stopped");

    // Disable the service
    println!("\nDisabling service...");
    let _ = Command::new("systemctl")
        .args(["--user", "disable", SERVICE_NAME])
        .status()
        .await;
    print_success("Service disabled");

    // Remove service file
    if service_path.exists() {
        std::fs::remove_file(&service_path)?;
        print_success(&format!("Removed: {:?}", service_path));
    } else {
        print_info("Service file not found (already removed?)");
    }

    // Reload systemd
    println!("\nReloading systemd...");
    let _ = Command::new("systemctl")
        .args(["--user", "daemon-reload"])
        .status()
        .await;
    print_success("Systemd daemon reloaded");

    println!("\n---");
    println!("Service uninstalled successfully!");

    Ok(())
}

/// Show the service status
pub async fn status() -> anyhow::Result<()> {
    let output = Command::new("systemctl")
        .args(["--user", "status", SERVICE_NAME])
        .output()
        .await?;

    println!("{}", String::from_utf8_lossy(&output.stdout));
    if !output.stderr.is_empty() {
        eprintln!("{}", String::from_utf8_lossy(&output.stderr));
    }

    Ok(())
}

/// Regenerate the service file content (used after backend/upgrade migration)
///
/// Returns true if the service file was updated, false if no service was installed.
pub fn regenerate_service_file() -> anyhow::Result<bool> {
    regenerate_service_file_at(&service_path())
}

/// Regenerate a specific systemd unit file without following symlinks.
pub fn regenerate_service_file_at(service_path: &std::path::Path) -> anyhow::Result<bool> {
    regenerate_service_file_at_with_bin(service_path, None)
}

/// Like [`regenerate_service_file_at`], but allows callers (such as sysroot
/// tests) to supply the `ExecStart` binary path instead of probing the host's
/// `/usr/bin/voxtype`.
pub fn regenerate_service_file_at_with_bin(
    service_path: &std::path::Path,
    voxtype_bin: Option<&str>,
) -> anyhow::Result<bool> {
    let Ok(meta) = std::fs::symlink_metadata(service_path) else {
        return Ok(false); // No service installed, nothing to update
    };
    if meta.file_type().is_symlink() {
        anyhow::bail!(
            "{} is a symbolic link; update its source instead of overwriting through the link",
            service_path.display()
        );
    }

    let content = match voxtype_bin {
        Some(bin) => generate_service_file_for(bin),
        None => generate_service_file(),
    };
    std::fs::write(service_path, &content)?;
    Ok(true)
}

/// `systemctl --user show-environment` output with neither WAYLAND_DISPLAY nor
/// DISPLAY set, so services started by the user manager have no display.
fn manager_env_lacks_display(show_env: &str) -> bool {
    !show_env.lines().any(|line| {
        line.split_once('=')
            .is_some_and(|(k, v)| (k == "WAYLAND_DISPLAY" || k == "DISPLAY") && !v.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A crash mid-meeting loses the audio until the daemon is back, so it
    /// restarts within a second, backs off, and never gives up.
    #[test]
    fn the_generated_unit_restarts_quickly_and_never_gives_up() {
        let unit = generate_service_file();
        for line in [
            "Restart=on-failure",
            "RestartSec=1",
            "RestartSteps=5",
            "RestartMaxDelaySec=30",
            "StartLimitIntervalSec=0",
            "Environment=DISABLE_RTKIT=1",
            "LimitRTPRIO=0",
            "RuntimeDirectoryPreserve=restart",
        ] {
            assert!(unit.lines().any(|l| l == line), "missing {line}");
        }
        let unit_section = unit.split("[Service]").next().unwrap();
        assert!(
            unit_section.contains("StartLimitIntervalSec=0"),
            "the start limit belongs in [Unit]"
        );
    }

    #[test]
    fn manager_env_lacks_display_reads_show_environment() {
        assert!(manager_env_lacks_display(
            "HOME=/home/u\nXDG_RUNTIME_DIR=/run/user/1000\n"
        ));
        assert!(manager_env_lacks_display("WAYLAND_DISPLAY=\n"));
        assert!(!manager_env_lacks_display(
            "HOME=/home/u\nWAYLAND_DISPLAY=wayland-1\n"
        ));
        assert!(!manager_env_lacks_display("DISPLAY=:0\n"));
    }

    #[test]
    fn parse_selinux_enforce_reads_sysfs_and_getenforce() {
        assert!(parse_selinux_enforce(Some("1\n"), None));
        assert!(!parse_selinux_enforce(Some("0\n"), Some("Enforcing")));
        assert!(parse_selinux_enforce(None, Some("Enforcing\n")));
        assert!(!parse_selinux_enforce(None, Some("Permissive\n")));
        assert!(!parse_selinux_enforce(None, Some("Disabled\n")));
        assert!(!parse_selinux_enforce(None, None));
    }

    #[test]
    fn appimage_outside_local_bin_detects_downloads_and_renamed_appimages() {
        let home = Path::new("/home/alice");
        assert!(appimage_outside_local_bin(
            Path::new("/home/alice/Downloads/voxtype-2.0.0-x86_64.AppImage"),
            true,
            Some(home),
            None,
        ));
        // Renamed AppImage without .AppImage extension, flagged via is_appimage.
        assert!(appimage_outside_local_bin(
            Path::new("/home/alice/Downloads/voxtype"),
            true,
            Some(home),
            None,
        ));
        assert!(!appimage_outside_local_bin(
            Path::new("/home/alice/.local/bin/voxtype.AppImage"),
            true,
            Some(home),
            None,
        ));
        assert!(!appimage_outside_local_bin(
            Path::new("/home/alice/custom-bin/voxtype.AppImage"),
            true,
            Some(home),
            Some(Path::new("/home/alice/custom-bin")),
        ));
        // Non-AppImage binary outside ~/.local/bin is not flagged.
        assert!(!appimage_outside_local_bin(
            Path::new("/usr/bin/voxtype"),
            false,
            Some(home),
            None,
        ));
    }

    #[test]
    fn parse_systemd_exec_start_extracts_binary_path() {
        let unit = "[Service]\nExecStart=/home/u/.local/bin/voxtype.AppImage daemon\n";
        assert_eq!(
            parse_systemd_exec_start(unit),
            Some(PathBuf::from("/home/u/.local/bin/voxtype.AppImage"))
        );
        let quoted = "[Service]\nExecStart=\"/home/u/My Apps/voxtype.AppImage\" daemon\n";
        assert_eq!(
            parse_systemd_exec_start(quoted),
            Some(PathBuf::from("/home/u/My Apps/voxtype.AppImage"))
        );
        assert_eq!(parse_systemd_exec_start("[Unit]\nDescription=x\n"), None);
    }

    #[test]
    fn should_recommend_portal_only_on_gnome_kde_wayland_without_typers_or_portal() {
        #[cfg_attr(not(feature = "portal"), allow(unused_mut))]
        let mut cfg = crate::config::Config::default();
        assert!(should_recommend_portal(
            DisplayServer::Wayland,
            false,
            false,
            &cfg
        ));
        assert!(!should_recommend_portal(
            DisplayServer::Wayland,
            true,
            false,
            &cfg
        ));
        assert!(!should_recommend_portal(
            DisplayServer::Wayland,
            false,
            true,
            &cfg
        ));
        assert!(!should_recommend_portal(
            DisplayServer::X11,
            false,
            false,
            &cfg
        ));

        #[cfg(feature = "portal")]
        {
            cfg.output.driver_order = Some(vec![crate::config::OutputDriver::Portal]);
            assert!(!should_recommend_portal(
                DisplayServer::Wayland,
                false,
                false,
                &cfg
            ));
        }
    }
}
