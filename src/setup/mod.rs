//! Setup module for voxtype installation and configuration
//!
//! Provides subcommands for:
//! - systemd service installation
//! - Waybar configuration generation
//! - Interactive model selection
//! - Output chain detection
//! - GPU backend management
//! - NPU backend management (Intel NPU via OpenVINO)
//! - Parakeet backend management
//! - Compositor integration (modifier key fix)
//! - Omarchy Settings panel linking

pub mod accel;
#[cfg(target_os = "macos")]
pub mod app_bundle;
pub mod binary;
pub mod browser_extension;
pub mod compositor;
pub mod distro;
pub mod dms;
pub mod doctor;
pub mod gpu;
#[cfg(target_os = "macos")]
pub mod hammerspoon;
#[cfg(target_os = "linux")]
pub mod icons;
pub mod install_hint;
pub mod lard;
pub mod launchd;
pub mod legacy_cleanup;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod manifest;
pub mod model;
pub mod npu;
pub mod omarchy;
pub mod parakeet;
pub mod progress;
pub mod punctuation;
pub mod quickshell;
pub mod remote;
pub mod skill;
pub mod systemd;
pub mod vad;
pub mod variant_check;
pub mod vulkan_check;
pub mod waybar;

use crate::config::Config;
use std::process::Stdio;
use tokio::process::Command;

/// Display server type
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DisplayServer {
    Wayland,
    X11,
    MacOS,
    Unknown,
}

impl std::fmt::Display for DisplayServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DisplayServer::Wayland => write!(f, "Wayland"),
            DisplayServer::X11 => write!(f, "X11"),
            DisplayServer::MacOS => write!(f, "macOS"),
            DisplayServer::Unknown => write!(f, "Unknown"),
        }
    }
}

/// Output tool status
#[derive(Debug)]
pub struct OutputToolStatus {
    pub name: &'static str,
    pub installed: bool,
    pub available: bool,
    pub path: Option<String>,
    pub note: Option<String>,
}

/// Complete output chain status
#[derive(Debug)]
pub struct OutputChainStatus {
    pub display_server: DisplayServer,
    /// Opt-in only, never in the default chain; persistent XDG RemoteDesktop portal.
    pub portal: OutputToolStatus,
    pub wtype: OutputToolStatus,
    pub eitype: OutputToolStatus,
    /// dotool sits third in the runtime fallback chain but was absent here,
    /// so `setup check` described a chain the daemon does not use (#507).
    pub dotool: OutputToolStatus,
    /// Opt-in only, never in the default chain; reported when installed.
    pub xdotool: OutputToolStatus,
    /// Opt-in only, never in the default chain; reported when installed.
    pub kwtype: OutputToolStatus,
    pub kwin_type: OutputToolStatus,
    /// Opt-in only, never in the default chain; Wayland input-method-v2.
    pub wl_ime_type: OutputToolStatus,
    pub ydotool: OutputToolStatus,
    pub ydotool_daemon: bool,
    pub wl_copy: OutputToolStatus,
    pub xclip: OutputToolStatus,
    /// The fcitx5-dictation add-on, answering on the session bus. Opt-in via
    /// `driver_order`, so it is only shown when present.
    pub fcitx5: OutputToolStatus,
    // macOS-specific
    pub osascript: OutputToolStatus,
    pub pbcopy: OutputToolStatus,
    pub primary_method: Option<String>,
}

/// Check if user is in a specific group
pub fn user_in_group(group: &str) -> bool {
    std::process::Command::new("groups")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains(group))
        .unwrap_or(false)
}

/// Get the voxtype binary path
pub fn get_voxtype_path() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "voxtype".to_string())
}

/// Return the `APPIMAGE` path only when the running executable actually lives
/// inside the same AppImage's `APPDIR`, ignoring an inherited `APPIMAGE` from
/// a parent AppImage such as an Electron editor's integrated terminal (#927).
pub fn own_appimage_path_from(
    appimage: Option<&str>,
    appdir: Option<&str>,
    current_exe: Option<&std::path::Path>,
) -> Option<std::path::PathBuf> {
    let appimage = appimage.filter(|s| !s.is_empty())?;
    let appdir = std::path::Path::new(appdir.filter(|s| !s.is_empty())?);
    let exe = current_exe?;
    if exe.starts_with(appdir) {
        return Some(std::path::PathBuf::from(appimage));
    }
    if let (Ok(canon_exe), Ok(canon_dir)) = (exe.canonicalize(), appdir.canonicalize()) {
        if canon_exe.starts_with(&canon_dir) {
            return Some(std::path::PathBuf::from(appimage));
        }
    }
    None
}

fn own_appimage_path(
    appimage: Option<&str>,
    appdir: Option<&str>,
    current_exe: Option<&std::path::Path>,
) -> Option<String> {
    own_appimage_path_from(appimage, appdir, current_exe).map(|p| p.to_string_lossy().into_owned())
}

/// Return true when the running executable lives inside Voxtype's own AppImage
/// mount (`APPIMAGE` and `APPDIR` are set and `current_exe()` is inside `APPDIR`).
pub fn is_running_in_own_appimage() -> bool {
    let appimage = std::env::var("APPIMAGE").ok();
    let appdir = std::env::var("APPDIR").ok();
    let exe = std::env::current_exe().ok();
    own_appimage_path_from(appimage.as_deref(), appdir.as_deref(), exe.as_deref()).is_some()
}

/// Return the persistent executable path for detached spawns and user-stored
/// references: the owning `.AppImage` file when running inside Voxtype's own
/// AppImage, otherwise `std::env::current_exe()`.
///
/// Inherited foreign `APPIMAGE`/`APPDIR` values (for example from an Electron
/// editor's integrated terminal) are ignored because `current_exe()` is outside
/// `APPDIR`.
pub fn persistent_exe_path() -> std::io::Result<std::path::PathBuf> {
    let exe = std::env::current_exe()?;
    let appimage = std::env::var("APPIMAGE").ok();
    let appdir = std::env::var("APPDIR").ok();
    if let Some(path) =
        own_appimage_path_from(appimage.as_deref(), appdir.as_deref(), Some(exe.as_path()))
    {
        return Ok(path);
    }
    Ok(exe)
}

/// Resolve the installation prefix (`<prefix>` such as `/usr` or `<mount>/usr`)
/// from a binary path under `<prefix>/bin/<name>`, `<prefix>/lib/voxtype/<name>`,
/// or `<prefix>/lib64/voxtype/<name>`.
pub fn exe_prefix_from(exe: &std::path::Path) -> Option<std::path::PathBuf> {
    let parent = exe.parent()?;
    let parent_name = parent.file_name()?;
    if parent_name == std::ffi::OsStr::new("bin") {
        let prefix = parent.parent()?;
        if !prefix.as_os_str().is_empty() {
            return Some(prefix.to_path_buf());
        }
        return None;
    }
    if parent_name == std::ffi::OsStr::new("voxtype") {
        let grandparent = parent.parent()?;
        let gp_name = grandparent.file_name()?;
        if gp_name == std::ffi::OsStr::new("lib") || gp_name == std::ffi::OsStr::new("lib64") {
            let prefix = grandparent.parent()?;
            if !prefix.as_os_str().is_empty() {
                return Some(prefix.to_path_buf());
            }
        }
    }
    None
}

/// Resolve the installation prefix for the currently running executable.
pub fn exe_prefix() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe_prefix_from(&exe)
}

/// Get the voxtype binary path for service files
///
/// In tiered mode (DEB/RPM packages), returns /usr/bin/voxtype (the symlink)
/// so backend switching only requires a service restart rather than regenerating
/// the service file.
pub fn get_voxtype_service_path() -> String {
    // AppImage: use the .AppImage file path only when voxtype itself is
    // running from that AppImage (#927).
    let appimage = std::env::var("APPIMAGE").ok();
    let appdir = std::env::var("APPDIR").ok();
    let exe = std::env::current_exe().ok();
    if let Some(appimage_path) =
        own_appimage_path(appimage.as_deref(), appdir.as_deref(), exe.as_deref())
    {
        return appimage_path;
    }

    const VOXTYPE_BIN: &str = "/usr/bin/voxtype";

    // If /usr/bin/voxtype exists (either as symlink or binary), use it
    // This allows backend switching to work with just a service restart
    if std::path::Path::new(VOXTYPE_BIN).exists() || std::fs::symlink_metadata(VOXTYPE_BIN).is_ok()
    {
        return VOXTYPE_BIN.to_string();
    }

    // Fallback to current exe (for non-standard installations)
    get_voxtype_path()
}

/// Print a success message
pub fn print_success(msg: &str) {
    println!("  \x1b[32m✓\x1b[0m {}", msg);
}

/// Print a failure message
pub fn print_failure(msg: &str) {
    println!("  \x1b[31m✗\x1b[0m {}", msg);
}

/// Print an info message
pub fn print_info(msg: &str) {
    println!("  \x1b[34mℹ\x1b[0m {}", msg);
}

/// Print a warning message
pub fn print_warning(msg: &str) {
    println!("  \x1b[33m⚠\x1b[0m {}", msg);
}

/// Detect the current display server
pub fn detect_display_server() -> DisplayServer {
    // Check for macOS first
    #[cfg(target_os = "macos")]
    {
        DisplayServer::MacOS
    }

    #[cfg(not(target_os = "macos"))]
    {
        // Check for Wayland first
        if std::env::var("WAYLAND_DISPLAY").is_ok() {
            return DisplayServer::Wayland;
        }
        // Check for X11
        if std::env::var("DISPLAY").is_ok() {
            return DisplayServer::X11;
        }
        DisplayServer::Unknown
    }
}

/// Get the path to a command if it exists
pub async fn get_command_path(cmd: &str) -> Option<String> {
    let output = Command::new("which").arg(cmd).output().await.ok()?;

    if output.status.success() {
        Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        None
    }
}

/// Check if ydotool daemon is running
pub async fn is_ydotool_daemon_running() -> bool {
    // Try using systemctl first
    let systemctl_check = Command::new("systemctl")
        .args(["--user", "is-active", "ydotool"])
        .output()
        .await;

    if let Ok(output) = systemctl_check {
        if output.status.success() {
            return true;
        }
    }

    // Fallback: try a no-op ydotool command
    Command::new("ydotool")
        .args(["type", ""])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Whether the running compositor implements `zwp_virtual_keyboard_manager_v1`,
/// which wtype requires.
///
/// KWin and Mutter do not, so wtype fails at runtime on KDE and GNOME however
/// cleanly it installed. wlroots-based compositors (Sway, Hyprland, River,
/// Niri) do. An unrecognised compositor is assumed to support it, because
/// wlroots derivatives are numerous and a wrong "unavailable" is worse than a
/// wrong "available" that still falls through the chain.
pub fn compositor_supports_virtual_keyboard() -> bool {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let lower = desktop.to_lowercase();
    !(lower.contains("kde") || lower.contains("plasma") || lower.contains("gnome"))
}

/// Every tool the output chain report looks up on PATH.
const OUTPUT_CHAIN_TOOLS: &[&str] = &[
    "wtype",
    "eitype",
    "dotool",
    "xdotool",
    "kwtype",
    "kwin-type",
    "wl-ime-type",
    "ydotool",
    "wl-copy",
    "xclip",
    "osascript",
    "pbcopy",
];

/// Detect the full output chain status
pub async fn detect_output_chain() -> OutputChainStatus {
    let mut paths = std::collections::HashMap::new();
    for tool in OUTPUT_CHAIN_TOOLS {
        paths.insert(*tool, get_command_path(tool).await);
    }
    let ydotool_daemon = if paths.get("ydotool").is_some_and(Option::is_some) {
        is_ydotool_daemon_running().await
    } else {
        false
    };
    let mut status = build_output_chain(
        detect_display_server(),
        compositor_supports_virtual_keyboard(),
        |tool| paths.get(tool).cloned().flatten(),
        ydotool_daemon,
    );
    #[cfg(all(feature = "portal", not(target_os = "macos")))]
    {
        let portal_available = crate::output::portal::probe_available().await;
        status.portal.available = portal_available;
        status.portal.note = (!portal_available)
            .then(|| "no RemoteDesktop portal with keyboard support".to_string());
    }
    let fcitx5_available = crate::output::fcitx5::add_on_reachable().await;
    status.fcitx5.installed = fcitx5_available;
    status.fcitx5.available = fcitx5_available;
    status.fcitx5.path = fcitx5_available.then(|| "fcitx5-dictation add-on on D-Bus".to_string());
    status
}

/// Output chain status without spawning anything: PATH lookups in-process,
/// and ydotoold assumed up when ydotool is installed (probing it means
/// running ydotool). For the daemon's startup check, which must stay fast
/// and only cares whether any output method could work at all.
pub fn detect_output_chain_quick() -> OutputChainStatus {
    build_output_chain(
        detect_display_server(),
        compositor_supports_virtual_keyboard(),
        |tool| which::which(tool).ok().map(|p| p.display().to_string()),
        true,
    )
}

/// Assemble the output chain status from tool lookups. Pure apart from the
/// `/dev/uinput` check for dotool, so the classification can be tested
/// without the tools installed. `compositor_supports_wtype` is
/// [`compositor_supports_virtual_keyboard`].
pub fn build_output_chain(
    display_server: DisplayServer,
    compositor_supports_wtype: bool,
    lookup: impl Fn(&str) -> Option<String>,
    ydotool_daemon_running: bool,
) -> OutputChainStatus {
    // Check wtype. Being on Wayland is not sufficient: wtype needs
    // zwp_virtual_keyboard_manager_v1, which neither KWin nor Mutter
    // implements, so on KDE and GNOME it installs cleanly and then silently
    // fails at runtime. Reporting it as available there sent users chasing a
    // driver that cannot work (#507, #650).
    let wtype_path = lookup("wtype");
    let wtype_installed = wtype_path.is_some();
    let wtype_available =
        wtype_installed && display_server == DisplayServer::Wayland && compositor_supports_wtype;
    let wtype_note = if wtype_installed && display_server != DisplayServer::Wayland {
        Some("Wayland only".to_string())
    } else if wtype_installed && !compositor_supports_wtype {
        Some("compositor lacks zwp_virtual_keyboard_v1".to_string())
    } else {
        None
    };

    // Check dotool
    let dotool_path = lookup("dotool");
    let dotool_installed = dotool_path.is_some();
    // dotool drives uinput, so it is independent of the display server and
    // works where wtype cannot. It does need write access to /dev/uinput.
    let dotool_uinput = std::path::Path::new("/dev/uinput").exists();
    let dotool_available = dotool_installed && dotool_uinput;
    let dotool_note = if dotool_installed && !dotool_uinput {
        Some("/dev/uinput not present".to_string())
    } else {
        None
    };

    // Check eitype
    let eitype_path = lookup("eitype");
    let eitype_installed = eitype_path.is_some();
    let eitype_available = eitype_installed && display_server == DisplayServer::Wayland;
    let eitype_note = if eitype_installed && display_server != DisplayServer::Wayland {
        Some("Wayland only".to_string())
    } else {
        None
    };

    // Check dotool. Same test the dotool driver applies at output time: on
    // PATH is enough, since it writes to uinput on Wayland, X11 and TTY alike.
    let dotool_path = lookup("dotool");
    let dotool_installed = dotool_path.is_some();

    // Check xdotool: it needs an X server (X11, or XWayland for X11 windows).
    let xdotool_path = lookup("xdotool");
    let xdotool_installed = xdotool_path.is_some();
    let has_x_display = std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty());
    let xdotool_available = xdotool_installed && has_x_display;
    let xdotool_note = if xdotool_installed && !has_x_display {
        Some("no X display (DISPLAY unset)".to_string())
    } else if xdotool_installed && display_server == DisplayServer::Wayland {
        Some("X11 (XWayland) windows only".to_string())
    } else {
        None
    };

    // Check kwtype: it types through KWin, so only a Plasma Wayland session.
    let kwtype_path = lookup("kwtype");
    let kwtype_installed = kwtype_path.is_some();
    let on_kde_wayland = crate::output::kwtype::is_kde_wayland();
    let kwtype_available = kwtype_installed && on_kde_wayland;
    let kwtype_note =
        (kwtype_installed && !on_kde_wayland).then(|| "KDE Plasma Wayland only".to_string());

    // Check kwin-type: also KDE Plasma Wayland only (KWin >= 6.8).
    let kwin_type_path = lookup("kwin-type");
    let kwin_type_installed = kwin_type_path.is_some();
    let kwin_type_available = kwin_type_installed && on_kde_wayland;
    let kwin_type_note =
        (kwin_type_installed && !on_kde_wayland).then(|| "KDE Plasma Wayland only".to_string());

    // Check wl-ime-type: opt-in Wayland input-method-v2 driver.
    let wl_ime_type_path = lookup("wl-ime-type");
    let wl_ime_type_installed = wl_ime_type_path.is_some();
    let wl_ime_type_available = wl_ime_type_installed && display_server == DisplayServer::Wayland;
    let wl_ime_type_note = (wl_ime_type_installed && display_server != DisplayServer::Wayland)
        .then(|| "Wayland only".to_string());

    // Check ydotool
    let ydotool_path = lookup("ydotool");
    let ydotool_installed = ydotool_path.is_some();
    let ydotool_daemon = ydotool_installed && ydotool_daemon_running;
    let ydotool_available = ydotool_installed && ydotool_daemon;
    let ydotool_note = if ydotool_installed && !ydotool_daemon {
        Some("daemon not running".to_string())
    } else {
        None
    };

    // Check wl-copy
    let wl_copy_path = lookup("wl-copy");
    let wl_copy_installed = wl_copy_path.is_some();
    let wl_copy_available = wl_copy_installed && display_server == DisplayServer::Wayland;
    let wl_copy_note = if wl_copy_installed && display_server != DisplayServer::Wayland {
        Some("Wayland only".to_string())
    } else {
        None
    };

    // Check xclip
    let xclip_path = lookup("xclip");
    let xclip_installed = xclip_path.is_some();
    let xclip_available = xclip_installed && display_server == DisplayServer::X11;
    let xclip_note = if xclip_installed && display_server != DisplayServer::X11 {
        Some("X11 only".to_string())
    } else {
        None
    };

    // Check osascript (macOS)
    let osascript_path = lookup("osascript");
    let osascript_installed = osascript_path.is_some();
    let osascript_available = osascript_installed && display_server == DisplayServer::MacOS;
    let osascript_note = if osascript_installed && !osascript_available {
        Some("macOS only".to_string())
    } else if osascript_available {
        Some("requires Accessibility permission".to_string())
    } else {
        None
    };

    // Check pbcopy (macOS)
    let pbcopy_path = lookup("pbcopy");
    let pbcopy_installed = pbcopy_path.is_some();
    let pbcopy_available = pbcopy_installed && display_server == DisplayServer::MacOS;
    let pbcopy_note = if pbcopy_installed && !pbcopy_available {
        Some("macOS only".to_string())
    } else {
        None
    };

    // Determine primary method
    let primary_method = if osascript_available {
        Some("osascript".to_string())
    } else if wtype_available {
        Some("wtype".to_string())
    } else if eitype_available {
        Some("eitype".to_string())
    } else if dotool_available {
        Some("dotool".to_string())
    } else if ydotool_available {
        Some("ydotool".to_string())
    } else if pbcopy_available {
        Some("pbcopy".to_string())
    } else if wl_copy_available || xclip_available {
        Some("clipboard".to_string())
    } else {
        None
    };

    let portal_installed = cfg!(all(feature = "portal", not(target_os = "macos")));
    let portal_note = if !portal_installed {
        Some("enable the `portal` cargo feature".to_string())
    } else {
        None
    };

    OutputChainStatus {
        display_server,
        portal: OutputToolStatus {
            name: "portal",
            installed: portal_installed,
            available: false,
            path: None,
            note: portal_note,
        },
        wtype: OutputToolStatus {
            name: "wtype",
            installed: wtype_installed,
            available: wtype_available,
            path: wtype_path,
            note: wtype_note,
        },
        eitype: OutputToolStatus {
            name: "eitype",
            installed: eitype_installed,
            available: eitype_available,
            path: eitype_path,
            note: eitype_note,
        },
        dotool: OutputToolStatus {
            name: "dotool",
            installed: dotool_installed,
            available: dotool_available,
            path: dotool_path,
            note: dotool_note,
        },
        xdotool: OutputToolStatus {
            name: "xdotool",
            installed: xdotool_installed,
            available: xdotool_available,
            path: xdotool_path,
            note: xdotool_note,
        },
        kwtype: OutputToolStatus {
            name: "kwtype",
            installed: kwtype_installed,
            available: kwtype_available,
            path: kwtype_path,
            note: kwtype_note,
        },
        kwin_type: OutputToolStatus {
            name: "kwin-type",
            installed: kwin_type_installed,
            available: kwin_type_available,
            path: kwin_type_path,
            note: kwin_type_note,
        },
        wl_ime_type: OutputToolStatus {
            name: "wl-ime-type",
            installed: wl_ime_type_installed,
            available: wl_ime_type_available,
            path: wl_ime_type_path,
            note: wl_ime_type_note,
        },
        ydotool: OutputToolStatus {
            name: "ydotool",
            installed: ydotool_installed,
            available: ydotool_available,
            path: ydotool_path,
            note: ydotool_note,
        },
        ydotool_daemon,
        wl_copy: OutputToolStatus {
            name: "wl-copy",
            installed: wl_copy_installed,
            available: wl_copy_available,
            path: wl_copy_path,
            note: wl_copy_note,
        },
        xclip: OutputToolStatus {
            name: "xclip",
            installed: xclip_installed,
            available: xclip_available,
            path: xclip_path,
            note: xclip_note,
        },
        fcitx5: OutputToolStatus {
            name: "fcitx5",
            installed: false,
            available: false,
            path: None,
            note: None,
        },
        osascript: OutputToolStatus {
            name: "osascript",
            installed: osascript_installed,
            available: osascript_available,
            path: osascript_path,
            note: osascript_note,
        },
        pbcopy: OutputToolStatus {
            name: "pbcopy",
            installed: pbcopy_installed,
            available: pbcopy_available,
            path: pbcopy_path,
            note: pbcopy_note,
        },
        primary_method,
    }
}

/// The output method the daemon will actually use for this config.
///
/// `detect_output_chain` only knows what is installed, and its
/// `primary_method` follows the default driver order. A configured `mode`
/// other than `type`, or a custom `driver_order`, changes what the daemon
/// really does, and the status report must say that instead.
pub fn configured_primary_method(
    status: &OutputChainStatus,
    output: &crate::config::OutputConfig,
) -> Option<String> {
    use crate::config::{OutputDriver, OutputMode};

    let clipboard = status.wl_copy.available || status.xclip.available || status.pbcopy.available;
    match output.mode {
        OutputMode::File => return Some("file".to_string()),
        OutputMode::Clipboard => return clipboard.then(|| "clipboard".to_string()),
        OutputMode::Paste => {
            if status.display_server == DisplayServer::MacOS {
                // macOS paste uses pbcopy + native CGEvent (with osascript fallback),
                // never Linux wtype/eitype/ydotool (#1315).
                return status.pbcopy.available.then(|| "paste".to_string());
            }
            let hyprland = (output.hyprland_require_original_window
                || output
                    .driver_order
                    .as_deref()
                    .is_some_and(|o| o.contains(&OutputDriver::Hyprland)))
                && crate::output::hyprland::available_quick();
            let keystroke = status.wtype.available
                || status.eitype.available
                || status.ydotool.available
                || hyprland;
            return (clipboard && keystroke).then(|| "paste".to_string());
        }
        OutputMode::Type => {}
    }

    let Some(order) = output.driver_order.as_deref() else {
        return status.primary_method.clone();
    };
    if status.display_server == DisplayServer::MacOS {
        // driver_order is not applied on macOS; the native chain is.
        return status.primary_method.clone();
    }
    for driver in order {
        let available = match driver {
            OutputDriver::Wtype => status.wtype.available,
            OutputDriver::Eitype => status.eitype.available,
            #[cfg(feature = "portal")]
            OutputDriver::Portal => status.portal.available,
            OutputDriver::Dotool => status.dotool.available,
            OutputDriver::Xdotool => status.xdotool.available,
            OutputDriver::Kwtype => status.kwtype.available,
            OutputDriver::KwinType => status.kwin_type.available,
            OutputDriver::WlImeType => status.wl_ime_type.available,
            OutputDriver::Ydotool => status.ydotool.available,
            OutputDriver::Clipboard => status.wl_copy.available,
            OutputDriver::Xclip => status.xclip.available,
            OutputDriver::Fcitx5 => status.fcitx5.available,
            // Native delivery needs no installed binary; the daemon checks
            // device readiness at each dictation instead.
            OutputDriver::Uinput => cfg!(target_os = "linux"),
            // Paste-only; type mode skips it.
            OutputDriver::Hyprland => false,
        };
        if available {
            return Some(match driver {
                OutputDriver::Clipboard | OutputDriver::Xclip => "clipboard".to_string(),
                other => other.to_string(),
            });
        }
    }
    // Paste-only entries cannot type. An explicit order that filters down
    // to nothing is copied, not reported as the default typing chain (#1308).
    if order.iter().all(|driver| !driver.types_text()) {
        return clipboard.then(|| "clipboard".to_string());
    }
    // The daemon appends clipboard to a custom order when this is on.
    (output.fallback_to_clipboard && clipboard).then(|| "clipboard".to_string())
}

/// Print output chain status
pub fn print_output_chain_status(status: &OutputChainStatus) {
    println!("\nOutput Chain:");

    // Display server
    let ds_info = match status.display_server {
        DisplayServer::Wayland => {
            let display = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
            format!("Wayland (WAYLAND_DISPLAY={})", display)
        }
        DisplayServer::X11 => {
            let display = std::env::var("DISPLAY").unwrap_or_default();
            format!("X11 (DISPLAY={})", display)
        }
        DisplayServer::MacOS => "macOS (Quartz)".to_string(),
        DisplayServer::Unknown => "Unknown (no WAYLAND_DISPLAY or DISPLAY set)".to_string(),
    };
    println!("  Display server:  {}", ds_info);

    // Show platform-specific tools
    if status.display_server == DisplayServer::MacOS {
        // macOS tools
        print_tool_status(&status.osascript, true);
        print_tool_status(&status.pbcopy, true);
    } else {
        // Linux tools
        // wtype
        print_tool_status(
            &status.wtype,
            status.display_server == DisplayServer::Wayland,
        );

        // eitype
        print_tool_status(
            &status.eitype,
            status.display_server == DisplayServer::Wayland,
        );

        // dotool: third in the runtime chain, and the working answer on
        // KDE and GNOME where wtype cannot be.
        print_tool_status(&status.dotool, true);

        // xdotool: opt-in through driver_order, so shown only when installed.
        if status.xdotool.installed {
            print_tool_status(&status.xdotool, true);
        }

        // kwtype: opt-in through driver_order, so shown only when installed.
        if status.kwtype.installed {
            print_tool_status(&status.kwtype, true);
        }

        // kwin-type: opt-in through driver_order, so shown only when installed.
        if status.kwin_type.installed {
            print_tool_status(&status.kwin_type, true);
        }

        // wl-ime-type: opt-in through driver_order, so shown only when installed.
        if status.wl_ime_type.installed {
            print_tool_status(&status.wl_ime_type, true);
        }

        // portal (compiled-in feature, opt-in through driver_order)
        {
            let pad = " ".repeat(14 - "portal".len());
            if !status.portal.installed {
                println!("  portal:{}  \x1b[90m- not built in\x1b[0m", pad);
            } else if status.portal.available {
                println!(
                    "  portal:{}  \x1b[32m✓\x1b[0m built in, RemoteDesktop portal available",
                    pad
                );
            } else {
                let note = status
                    .portal
                    .note
                    .as_deref()
                    .map(|n| format!(" ({})", n))
                    .unwrap_or_default();
                println!(
                    "  portal:{}  \x1b[33m⚠\x1b[0m built in, portal unavailable{}",
                    pad, note
                );
            }
        }

        // ydotool
        if status.ydotool.installed {
            let daemon_status = if status.ydotool_daemon {
                "\x1b[32mdaemon running\x1b[0m"
            } else {
                "\x1b[31mdaemon not running\x1b[0m"
            };
            if let Some(ref path) = status.ydotool.path {
                if status.ydotool.available {
                    println!(
                        "  ydotool:         \x1b[32m✓\x1b[0m installed ({}), {}",
                        path, daemon_status
                    );
                } else {
                    println!(
                        "  ydotool:         \x1b[33m⚠\x1b[0m installed ({}), {}",
                        path, daemon_status
                    );
                }
            }
        } else {
            println!("  ydotool:         \x1b[31m✗\x1b[0m not installed");
        }

        // wl-copy
        print_tool_status(
            &status.wl_copy,
            status.display_server == DisplayServer::Wayland,
        );

        // xclip (only show on X11 or if installed)
        if status.display_server == DisplayServer::X11 || status.xclip.installed {
            print_tool_status(&status.xclip, status.display_server == DisplayServer::X11);
        }

        // fcitx5 (opt-in; only shown when the fcitx5-dictation add-on answers)
        if status.fcitx5.available {
            print_tool_status(&status.fcitx5, true);
        }
    }

    // Summary
    println!();
    if let Some(ref method) = status.primary_method {
        let method_desc = match method.as_str() {
            "osascript" => "osascript (AppleScript/System Events)",
            "pbcopy" => "pbcopy (clipboard, requires manual paste)",
            "portal" => "portal (RemoteDesktop, persistent session)",
            "wtype" => "wtype (CJK supported)",
            "eitype" => "eitype (libei, GNOME/KDE native)",
            "dotool" => "dotool (keyboard layouts via dotool_xkb_layout)",
            "xdotool" => "xdotool (X11 via XTEST)",
            "kwtype" => "kwtype (KDE Plasma Wayland via KWin)",
            "kwin-type" => "kwin-type (KDE Plasma Wayland via KWin >= 6.8)",
            "wl-ime-type" => "wl-ime-type (Wayland input-method-v2, no key presses)",
            "ydotool" => "ydotool (CJK not supported)",
            "clipboard" => "clipboard (requires manual paste)",
            "fcitx5" => "fcitx5 (input method, no key presses)",
            _ => method.as_str(),
        };
        match method.as_str() {
            "file" => println!("  \x1b[32m→\x1b[0m Text will be written to a file (mode = \"file\")"),
            "paste" => println!(
                "  \x1b[32m→\x1b[0m Text will be pasted: clipboard, then a paste keystroke (mode = \"paste\")"
            ),
            _ => println!("  \x1b[32m→\x1b[0m Text will be typed via {}", method_desc),
        }
    } else {
        println!("  \x1b[31m→\x1b[0m No text output method available!");
        if status.display_server == DisplayServer::MacOS {
            println!("    osascript should be available on macOS");
        } else {
            println!("    Install wtype (Wayland), eitype (GNOME/KDE), dotool, or ydotool for typing support");
        }
    }
}

fn print_tool_status(tool: &OutputToolStatus, is_relevant: bool) {
    if tool.installed {
        let path = tool.path.as_deref().unwrap_or("?");
        let note = tool
            .note
            .as_deref()
            .map(|n| format!(" ({})", n))
            .unwrap_or_default();

        if tool.available {
            println!(
                "  {}:{}  \x1b[32m✓\x1b[0m installed ({}){}",
                tool.name,
                " ".repeat(14 - tool.name.len()),
                path,
                note
            );
        } else if is_relevant {
            println!(
                "  {}:{}  \x1b[33m⚠\x1b[0m installed ({}){}",
                tool.name,
                " ".repeat(14 - tool.name.len()),
                path,
                note
            );
        } else {
            println!(
                "  {}:{}  \x1b[90m✓ installed ({}){}\x1b[0m",
                tool.name,
                " ".repeat(14 - tool.name.len()),
                path,
                note
            );
        }
    } else if is_relevant {
        println!(
            "  {}:{}  \x1b[31m✗\x1b[0m not installed",
            tool.name,
            " ".repeat(14 - tool.name.len())
        );
    } else {
        println!(
            "  {}:{}  \x1b[90m- not installed\x1b[0m",
            tool.name,
            " ".repeat(14 - tool.name.len())
        );
    }
}

/// Which engine a `voxtype setup --model <name>` argument refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModelKind {
    Whisper,
    Parakeet,
    SenseVoice,
    Moonshine,
    Paraformer,
    Dolphin,
    Omnilingual,
    Cohere,
    CohereGguf,
    ParakeetGguf,
    Gguf,
    TinyAsr,
    TinyLid,
    OpenVino,
}

/// Resolve a `--model` name to the engine that owns it.
///
/// Whisper wins name collisions. `small` names both a Whisper model and
/// SenseVoice's int8 export, and it meant Whisper for every release before
/// SenseVoice existed, so resolving it to SenseVoice made
/// `setup --download --model small` unable to fetch Whisper small at all: it
/// failed the `sensevoice` feature gate on Whisper builds, and on ONNX builds
/// it would have downloaded a different engine's model. The same holds for
/// Moonshine's `base`/`tiny` and Dolphin's `base`. Every colliding name stays
/// reachable under its directory form (`sensevoice-small`, `moonshine-base`,
/// `dolphin-base`), which is what `model_catalog::download_arg` advertises.
pub(crate) fn classify_model_override(name: &str) -> anyhow::Result<ModelKind> {
    if model::is_valid_model(name) {
        Ok(ModelKind::Whisper)
    } else if model::is_parakeet_model(name) {
        Ok(ModelKind::Parakeet)
    } else if model::is_sensevoice_model(name) {
        Ok(ModelKind::SenseVoice)
    } else if model::is_moonshine_model(name) {
        Ok(ModelKind::Moonshine)
    } else if model::is_paraformer_model(name) {
        Ok(ModelKind::Paraformer)
    } else if model::is_dolphin_model(name) {
        Ok(ModelKind::Dolphin)
    } else if model::is_omnilingual_model(name) {
        Ok(ModelKind::Omnilingual)
    } else if model::is_cohere_model(name) {
        Ok(ModelKind::Cohere)
    } else if let Some(gguf) = model::find_gguf_model(name) {
        Ok(match gguf.engine {
            "parakeet" => ModelKind::ParakeetGguf,
            "cohere" => ModelKind::CohereGguf,
            "gguf" => ModelKind::Gguf,
            _ => unreachable!(),
        })
    } else if model::is_openvino_model(name) {
        Ok(ModelKind::OpenVino)
    } else if model::is_tinylid_model(name) {
        Ok(ModelKind::TinyLid)
    } else if model::is_tinyasr_model(name) {
        Ok(ModelKind::TinyAsr)
    } else if let Some(pending) = model::find_pending_gguf_model(name) {
        anyhow::bail!(
            "GGUF model '{}' is pinned but pending publication{}; it is not downloadable or selectable yet.",
            pending.name,
            if pending.license_gated {
                " and license clearance"
            } else {
                ""
            }
        )
    } else {
        anyhow::bail!(
            "Unknown model '{}'.\n  Whisper: {}\n  Parakeet: {}\n  SenseVoice: {}\n  \
             Moonshine: {}\n  Paraformer: {}\n  Dolphin: {}\n  Omnilingual: {}\n  \
             Cohere: {}\n  TinyASR: {}\n  OpenVINO: {}",
            name,
            model::valid_model_names().join(", "),
            model::parakeet_setup_model_names().join(", "),
            model::sensevoice_setup_model_names().join(", "),
            model::moonshine_setup_model_names().join(", "),
            model::paraformer_setup_model_names().join(", "),
            model::dolphin_setup_model_names().join(", "),
            model::omnilingual_setup_model_names().join(", "),
            model::cohere_setup_model_names().join(", "),
            model::tinyasr_setup_model_names().join(", "),
            model::valid_openvino_model_names().join(", "),
        )
    }
}

/// How `run_setup` reaches an ONNX engine whose download path was built for
/// the interactive picker (#687): the same registry lookup, R2 download, and
/// post-download validator, addressed by function pointer so one branch
/// serves every such engine.
/// The problem and the fix `voxtype setup --model` prints when this binary
/// was built without the engine a model needs. The fix comes from
/// [`install_hint`]: switch to an installed variant, add one to an AUR
/// build, reinstall a package, install another Nix flake package, or, only
/// for a source build, rebuild with the feature.
fn missing_engine_lines(
    display: &str,
    model: &str,
    feature: &str,
    hint: &install_hint::Hint,
) -> (String, String) {
    (
        format!(
            "{display} model '{model}' needs the '{feature}' feature, \
             which this voxtype binary was built without"
        ),
        format!("       To fix this, {hint}."),
    )
}

/// Print [`missing_engine_lines`] for this machine's install and return the
/// error that ends the setup run.
fn report_missing_engine(display: &str, model: &str, feature: &'static str) -> anyhow::Error {
    let hint = install_hint::hint(install_hint::Need::Feature(feature));
    let (problem, fix) = missing_engine_lines(display, model, feature, &hint);
    print_failure(&problem);
    println!("{fix}");
    anyhow::anyhow!("{feature} feature not enabled")
}

/// Report that a retired 1.x ONNX model/engine was removed in voxtype 2.0 and
/// point the user to `voxtype setup migrate`.
fn report_retired_onnx_engine(display: &str, model: &str) -> anyhow::Error {
    print_failure(&format!(
        "{display} ONNX model '{model}' is not supported in voxtype 2.0 (ONNX Runtime was removed)"
    ));
    println!("       Run `voxtype setup migrate` to switch to a 2.0 GGUF or Whisper model.");
    anyhow::anyhow!("{display} ONNX was removed in voxtype 2.0")
}

struct OnnxSetupRoute {
    /// Name shown in status lines.
    display: &'static str,
    /// Engine name written to the config on --activate.
    engine: &'static str,
    /// Whether this binary can run the engine. The registry and downloader
    /// are compiled unconditionally, but fetching a model the binary can't
    /// load helps nobody, so the gate matches the older per-engine branches.
    enabled: bool,
    /// On-disk directory under the models dir.
    dir_name: fn(&str) -> Option<&'static str>,
    /// Config value --activate writes. Moonshine keeps its short name (the
    /// `[moonshine]` default and what the picker writes); the others use the
    /// directory name, matching their config defaults.
    config_value: fn(&str) -> Option<&'static str>,
    validate: fn(&std::path::Path) -> anyhow::Result<()>,
    download: fn(&str) -> anyhow::Result<()>,
}

fn onnx_setup_route(kind: ModelKind) -> Option<OnnxSetupRoute> {
    match kind {
        ModelKind::Moonshine => Some(OnnxSetupRoute {
            display: "Moonshine",
            engine: "moonshine",
            enabled: false,
            dir_name: model::moonshine_dir_name,
            config_value: model::moonshine_config_name,
            validate: model::validate_moonshine_model,
            download: model::download_moonshine_model,
        }),
        ModelKind::Paraformer => Some(OnnxSetupRoute {
            display: "Paraformer",
            engine: "paraformer",
            enabled: false,
            dir_name: model::paraformer_dir_name,
            config_value: model::paraformer_dir_name,
            validate: model::validate_onnx_ctc_model,
            download: model::download_paraformer_model,
        }),
        ModelKind::Dolphin => Some(OnnxSetupRoute {
            display: "Dolphin",
            engine: "dolphin",
            enabled: false,
            dir_name: model::dolphin_dir_name,
            config_value: model::dolphin_dir_name,
            validate: model::validate_onnx_ctc_model,
            download: model::download_dolphin_model,
        }),
        ModelKind::Omnilingual => Some(OnnxSetupRoute {
            display: "Omnilingual",
            engine: "omnilingual",
            enabled: false,
            dir_name: model::omnilingual_dir_name,
            config_value: model::omnilingual_dir_name,
            validate: model::validate_onnx_ctc_model,
            download: model::download_omnilingual_model,
        }),
        ModelKind::Cohere => Some(OnnxSetupRoute {
            display: "Cohere Transcribe",
            engine: "cohere",
            enabled: false,
            dir_name: model::cohere_dir_name,
            config_value: model::cohere_dir_name,
            validate: model::validate_cohere_model,
            download: model::download_cohere_model,
        }),
        _ => None,
    }
}

/// Set `driver_order = ["portal"]` under `[output]` in a newly generated
/// configuration string, preserving valid TOML.
pub fn apply_portal_driver_order(config_toml: &str) -> String {
    const COMMENTED_DEFAULT: &str =
        "# driver_order = [\"wtype\", \"dotool\", \"ydotool\", \"clipboard\"]";
    const PORTAL_LINE: &str = "driver_order = [\"portal\"]";

    if config_toml.contains(COMMENTED_DEFAULT) {
        return config_toml.replacen(COMMENTED_DEFAULT, PORTAL_LINE, 1);
    }

    let mut out = String::with_capacity(config_toml.len() + PORTAL_LINE.len() + 16);
    let mut inserted = false;
    for chunk in config_toml.split_inclusive('\n') {
        out.push_str(chunk);
        if !inserted && chunk.trim() == "[output]" {
            if !chunk.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(PORTAL_LINE);
            out.push('\n');
            inserted = true;
        }
    }
    if !inserted {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str("\n[output]\n");
        out.push_str(PORTAL_LINE);
        out.push('\n');
    }
    out
}

/// Pure decision helper for [`maybe_apply_portal_driver_order`].
pub fn should_auto_configure_portal(
    display_server: DisplayServer,
    compositor_supports_wtype: bool,
    has_cli_typer: bool,
    portal_available: bool,
) -> bool {
    display_server == DisplayServer::Wayland
        && !compositor_supports_wtype
        && !has_cli_typer
        && portal_available
}

/// On GNOME or KDE Wayland with no CLI typers installed and a working
/// RemoteDesktop portal, enable `driver_order = ["portal"]` in a newly created
/// config. Returns `(config_toml, applied)`.
pub async fn maybe_apply_portal_driver_order(config_toml: &str) -> (String, bool) {
    if detect_display_server() != DisplayServer::Wayland || compositor_supports_virtual_keyboard() {
        return (config_toml.to_string(), false);
    }
    let has_cli_typer = ["wtype", "eitype", "dotool", "ydotool"]
        .iter()
        .any(|tool| which::which(tool).is_ok());
    if has_cli_typer {
        return (config_toml.to_string(), false);
    }
    #[cfg(all(feature = "portal", not(target_os = "macos")))]
    let portal_available = crate::output::portal::probe_available().await;
    #[cfg(not(all(feature = "portal", not(target_os = "macos"))))]
    let portal_available = false;

    if should_auto_configure_portal(
        DisplayServer::Wayland,
        false,
        has_cli_typer,
        portal_available,
    ) {
        (apply_portal_driver_order(config_toml), true)
    } else {
        (config_toml.to_string(), false)
    }
}

/// Run setup tasks (non-blocking, no red X errors)
///
/// Flags:
/// - `download`: Download model if missing
/// - `model_override`: Specific model to download (use with `download`)
/// - `quiet`: Suppress ALL output (for scripting/automation)
/// - `no_post_install`: Suppress only "Next steps" instructions
/// - `activate`: Also point the config at the model that was handled
///
/// `activate` is off by default because downloading is not selecting.
/// Fetching a model used to rewrite `engine` and `<engine>.model` in the
/// user's config as a side effect, which meant a GUI's Download button
/// silently changed which engine the daemon would load, and the documented
/// "pre-download your secondary models" sequence in `docs/CONFIGURATION.md`
/// left the config pointing at whichever model happened to be fetched last.
/// Model selection belongs to `voxtype config set`, the TUI, and the
/// interactive picker (`voxtype setup model`), all of which write it
/// explicitly.
pub async fn run_setup(
    config: &Config,
    download: bool,
    model_override: Option<&str>,
    quiet: bool,
    no_post_install: bool,
    activate: bool,
) -> anyhow::Result<()> {
    if let Some(name) = model_override {
        if let Some(resolved) = crate::model_catalog::resolve_model(name) {
            if matches!(resolved.engine, "parakeet" | "cohere") {
                crate::model_selection::validate_backend(resolved.engine, name)
                    .map_err(anyhow::Error::msg)?;
                if !download {
                    crate::model_selection::validate_ready(resolved.engine, name)
                        .map_err(anyhow::Error::msg)?;
                }
            }
        }
    }
    if !quiet {
        println!("Voxtype Setup\n");
        println!("=============\n");

        // Ensure directories exist first
        println!("Creating directories...");
    }
    Config::ensure_directories()?;
    if !quiet {
        print_success(&format!(
            "Config directory: {:?}",
            Config::config_dir().unwrap_or_default()
        ));
        print_success(&format!("Models directory: {:?}", Config::models_dir()));
    }

    // Provisioning weights is not selection, including on a fresh installation.
    // --activate writes its selection only after a successful download below.
    if let Some(config_path) = Config::default_path().filter(|_| !download) {
        if !config_path.exists() {
            if !quiet {
                println!("\nCreating default config file...");
            }
            let (content, portal_configured) =
                maybe_apply_portal_driver_order(&crate::config::new_config_content()).await;
            std::fs::write(&config_path, content)?;
            if !quiet {
                print_success(&format!("Created: {:?}", config_path));
                if portal_configured {
                    print_info(
                        "Configured [output] driver_order = [\"portal\"] (RemoteDesktop portal)",
                    );
                }
            }
        } else if !quiet {
            print_success(&format!("Config file: {:?}", config_path));
        }
    }

    let models_dir = Config::models_dir();

    if !quiet {
        let hex = npu::probe_hexagon_npu();
        if hex.detected {
            npu::print_hexagon_status(&hex);
        }
    }

    // Set when the run ends with a model on disk that can't be loaded, so the
    // summary doesn't report success over it.
    let mut left_damaged = false;

    // Which engine `--model` (or a configured non-Whisper catalog GGUF/TinyASR
    // model when `--model` is omitted) named, rejecting unknown `--model` overrides.
    let configured_catalog_model = if model_override.is_none()
        && matches!(
            config.engine,
            crate::config::TranscriptionEngine::Parakeet
                | crate::config::TranscriptionEngine::Cohere
                | crate::config::TranscriptionEngine::Gguf
                | crate::config::TranscriptionEngine::TinyAsr
        ) {
        let configured = config.model_name();
        if config.engine == crate::config::TranscriptionEngine::TinyAsr {
            model::find_tinyasr_model(configured).map(|m| m.name)
        } else {
            model::find_gguf_model(configured).map(|_| configured)
        }
    } else {
        None
    };
    let effective_model = model_override.or(configured_catalog_model);
    let kind = match effective_model {
        Some(name) => Some(classify_model_override(name)?),
        None => None,
    };
    let is_parakeet = kind == Some(ModelKind::Parakeet);
    let is_sensevoice = kind == Some(ModelKind::SenseVoice);
    let is_openvino = kind == Some(ModelKind::OpenVino);
    let is_tinyasr = kind == Some(ModelKind::TinyAsr);
    let is_tinylid = kind == Some(ModelKind::TinyLid);
    let is_gguf = matches!(
        kind,
        Some(ModelKind::CohereGguf | ModelKind::ParakeetGguf | ModelKind::Gguf)
    );

    if let Some(route) = kind.and_then(onnx_setup_route) {
        // Engines whose downloads were picker-only until #687: routed
        // through the same registry + R2 + validator path the picker uses.
        let model_name = model_override.unwrap(); // Safe: a route implies Some

        if !quiet {
            println!("\n{} model...", route.display);
        }

        if !route.enabled {
            return Err(report_retired_onnx_engine(route.display, model_name));
        }

        let dir_name = (route.dir_name)(model_name).unwrap(); // Safe: classifier matched
        let model_path = models_dir.join(dir_name);
        let model_valid = model_path.exists() && (route.validate)(&model_path).is_ok();

        // Downloading is not selecting (#610): the config is only touched
        // behind --activate, exactly like the branches below.
        let apply_activation = || -> anyhow::Result<()> {
            let value = (route.config_value)(model_name).unwrap();
            model::set_engine_model_config(route.engine, value)?;
            if !quiet {
                print_success(&format!(
                    "Config updated: engine = \"{}\", model = \"{}\"",
                    route.engine, value
                ));
            }
            Ok(())
        };

        if model_valid {
            if !quiet {
                let size = std::fs::read_dir(&model_path)
                    .map(|entries| {
                        entries
                            .flatten()
                            .filter_map(|e| e.metadata().ok())
                            .map(|m| m.len() as f64 / 1024.0 / 1024.0)
                            .sum::<f64>()
                    })
                    .unwrap_or(0.0);
                print_success(&format!("Model ready: {} ({:.0} MB)", model_name, size));
            }
            if activate {
                apply_activation()?;
            }
        } else if download {
            (route.download)(model_name)?;
            if activate {
                apply_activation()?;
            }
        } else if !quiet {
            print_info(&format!("Model '{}' not downloaded yet", model_name));
            println!(
                "       Run: voxtype setup --download --model {}",
                model_name
            );
        }
    } else if is_gguf {
        let name = effective_model.unwrap(); // Safe: classifier matched GGUF
        let model = model::find_gguf_model(name).unwrap();
        let path = models_dir.join(model.name);
        if !model.compiled() {
            let hint = install_hint::hint(install_hint::Need::Feature(model.feature()));
            let (problem, fix) = missing_engine_lines("GGUF", name, model.feature(), &hint);
            anyhow::bail!("{problem}.\n{}", fix.trim_start());
        }
        let verification = model::verify_gguf_model(&path, model);
        match &verification {
            Ok(()) => {
                if !quiet {
                    print_success(&format!(
                        "Model ready: {} ({:.2} GB)",
                        name,
                        model.size as f64 / 1e9
                    ));
                }
            }
            Err(_) if download => model::download_gguf_model(name)?,
            Err(e) if path.exists() => {
                left_damaged = true;
                if !quiet {
                    print_failure(&format!("Model '{}' failed verification: {}", name, e));
                    println!("       Run: voxtype setup --download --model {}", name);
                }
            }
            Err(_) => {
                if !quiet {
                    print_info(&format!("Model '{}' not downloaded yet", name));
                    println!("       Run: voxtype setup --download --model {}", name);
                }
            }
        }
        if activate && (verification.is_ok() || download) {
            model::set_engine_model_config(model.engine, model.name)?;
            if !quiet {
                print_success(&format!(
                    "Config updated: engine = \"{}\", model = \"{}\"",
                    model.engine, model.name
                ));
            }
        }
    } else if is_tinylid {
        let lid_path = models_dir.join(model::TINYLID_MODEL.name);
        let verification = model::verify_tinylid_model(&lid_path);
        match &verification {
            Ok(()) => {
                if !quiet {
                    print_success(&format!(
                        "Model ready: {} ({:.1} MB)",
                        model::TINYLID_MODEL.name,
                        model::TINYLID_MODEL.size as f64 / 1e6
                    ));
                }
            }
            Err(_) if download => model::download_tinylid_model()?,
            Err(e) if lid_path.exists() => {
                left_damaged = true;
                if !quiet {
                    print_failure(&format!(
                        "Model '{}' failed verification: {}",
                        model::TINYLID_MODEL.name,
                        e
                    ));
                    println!(
                        "       Run: voxtype setup --download --model {}",
                        model::TINYLID_MODEL.name
                    );
                }
            }
            Err(_) => {
                if !quiet {
                    print_info(&format!(
                        "Model '{}' not downloaded yet",
                        model::TINYLID_MODEL.name
                    ));
                    println!(
                        "       Run: voxtype setup --download --model {}",
                        model::TINYLID_MODEL.name
                    );
                }
            }
        }
    } else if is_tinyasr {
        let name = effective_model.unwrap();
        let pack = model::find_tinyasr_model(name).unwrap();
        let path = models_dir.join(pack.name);
        let verification = model::verify_tinyasr_model(&path, pack);
        match &verification {
            Ok(()) => {
                if !quiet {
                    print_success(&format!(
                        "Model ready: {} ({:.1} MB)",
                        pack.name,
                        pack.size as f64 / 1e6
                    ));
                }
                if download && pack.is_multilingual() {
                    model::ensure_tinylid_model_in(&models_dir)?;
                }
            }
            Err(_) if download => model::download_tinyasr_model(pack.name)?,
            Err(e) if path.exists() => {
                left_damaged = true;
                if !quiet {
                    print_failure(&format!("Model '{}' failed verification: {}", pack.name, e));
                    println!("       Run: voxtype setup --download --model {}", pack.name);
                }
            }
            Err(_) => {
                if !quiet {
                    print_info(&format!("Model '{}' not downloaded yet", pack.name));
                    println!("       Run: voxtype setup --download --model {}", pack.name);
                }
            }
        }
        if activate && (verification.is_ok() || download) {
            model::set_engine_model_config("tinyasr", pack.name)?;
            if !quiet {
                print_success(&format!(
                    "Config updated: engine = \"tinyasr\", model = \"{}\"",
                    pack.name
                ));
            }
        }
    } else if is_openvino {
        // Handle OpenVINO model
        #[allow(unused_variables)]
        let model_name = model_override.unwrap(); // Safe: is_openvino implies Some

        if !quiet {
            println!("\nOpenVINO Whisper model...");
        }

        #[cfg(not(feature = "openvino-whisper"))]
        {
            return Err(report_missing_engine(
                "OpenVINO",
                model_name,
                "openvino-whisper",
            ));
        }

        #[cfg(feature = "openvino-whisper")]
        {
            let dir_name = model::openvino_dir_name(model_name).unwrap();
            let model_path = models_dir.join(dir_name);
            let model_valid =
                model_path.exists() && model::validate_openvino_model(&model_path).is_ok();

            if model_valid {
                if !quiet {
                    let size = std::fs::read_dir(&model_path)
                        .map(|entries| {
                            entries
                                .flatten()
                                .filter_map(|e| e.metadata().ok())
                                .map(|m| m.len() as f64 / 1024.0 / 1024.0)
                                .sum::<f64>()
                        })
                        .unwrap_or(0.0);
                    print_success(&format!("Model ready: {} ({:.0} MB)", model_name, size));
                }
                if activate {
                    model::set_openvino_config(model_name)?;
                    if !quiet {
                        print_success(&format!(
                            "Config updated: engine = \"openvino\", model = \"{}\"",
                            model_name
                        ));
                    }
                }
                // A failed first compile leaves valid downloaded IR files in
                // place, so a --download retry (or activating the model) must
                // still get a chance at NPU preparation. The compile is
                // skipped when this model's cache blob already exists.
                if download || activate {
                    model::prepare_openvino_model(model_name, config);
                }
            } else if download {
                model::download_openvino_model(model_name)?;
                if activate {
                    model::set_openvino_config(model_name)?;
                    if !quiet {
                        print_success(&format!(
                            "Config updated: engine = \"openvino\", model = \"{}\"",
                            model_name
                        ));
                    }
                }
                model::prepare_openvino_model(model_name, config);
            } else if !quiet {
                print_info(&format!("Model '{}' not downloaded yet", model_name));
                println!(
                    "       Run: voxtype setup --download --model {}",
                    model_name
                );
            }
        }
    } else if is_sensevoice {
        // Handle SenseVoice model
        #[allow(unused_variables)]
        let model_name = model_override.unwrap(); // Safe: is_sensevoice implies Some

        if !quiet {
            println!("\nSenseVoice model...");
        }

        {
            print_failure(&format!(
                "SenseVoice ONNX model '{}' was removed in 2.0; use the SenseVoice GGUF model instead",
                model_name
            ));
            anyhow::bail!("SenseVoice ONNX was removed in 2.0");
        }
    } else if is_parakeet {
        // Handle Parakeet model
        #[allow(unused_variables)]
        let model_name = model_override.unwrap(); // Safe: is_parakeet implies Some

        if !quiet {
            println!("\nParakeet model...");
        }

        {
            print_failure(&format!(
                "Parakeet ONNX model '{}' was removed in 2.0; use a Parakeet GGUF model (e.g. parakeet-ultra-Q8_0.gguf)",
                model_name
            ));
            anyhow::bail!("Parakeet ONNX was removed in 2.0");
        }
    } else {
        // Handle Whisper model
        if !quiet {
            println!("\nWhisper model...");
        }

        // An override reaching here is already a known Whisper name; the
        // config default is taken as-is, since it may be a path to a .bin.
        let model_name: &str = model_override.unwrap_or(&config.whisper.model);

        let model_filename = crate::transcribe::whisper::get_model_filename(model_name);
        let model_path = models_dir.join(&model_filename);

        // Existence isn't enough: a file left by an interrupted download from
        // an older voxtype (or an error page saved under the model's name)
        // must not read as ready, or `--download` would refuse to replace the
        // very file the user is trying to repair. The ONNX branches already
        // gate on their per-engine validators.
        let damaged = if model_path.exists() {
            model::validate_download(&model_path, None, model::ContentCheck::Ggml).err()
        } else {
            None
        };

        if model_path.exists() && damaged.is_none() {
            let bytes = std::fs::metadata(&model_path).map(|m| m.len()).unwrap_or(0);
            if !quiet {
                let size = bytes as f64 / 1024.0 / 1024.0;
                print_success(&format!("Model ready: {} ({:.0} MB)", model_name, size));
            }
            // Report the existing file as complete so a progress bar driven by
            // these events finishes rather than jumping straight to `done`.
            progress::file_already_complete(model_name, &model_filename, bytes);
            if activate {
                model::set_model_config(model_name)?;
                if !quiet {
                    print_success(&format!("Config updated to use '{}'", model_name));
                }
            }
        } else if download {
            if !quiet {
                if let Some(problem) = &damaged {
                    print_warning(&format!(
                        "Existing '{}' is damaged ({}); replacing it",
                        model_name, problem
                    ));
                }
                println!("  Downloading {}...", model_name);
            }
            model::download_model(model_name)?;
            if activate {
                model::set_model_config(model_name)?;
                if !quiet {
                    print_success(&format!("Config updated to use '{}'", model_name));
                }
            }
        } else {
            if let Some(problem) = &damaged {
                left_damaged = true;
                if !quiet {
                    print_failure(&format!("Model '{}' is damaged: {}", model_name, problem));
                    // A custom path isn't something --download can fetch.
                    if model::is_valid_model(model_name) {
                        println!(
                            "       Replace it with: voxtype setup --download --model {}",
                            model_name
                        );
                    } else {
                        println!("       Replace the file, or point [whisper] model at a model voxtype can download.");
                    }
                }
            } else if !quiet {
                print_info(&format!("Model '{}' not downloaded yet", model_name));
                println!("       Run: voxtype setup --download");
            }
        }
    }

    // Turn on LARD disfluency cleanup by default when explicit English is
    // configured and text.lard_disfluency has not yet been set (#1006).
    if let Some(config_path) = Config::default_path().filter(|p| p.exists()) {
        let interactive = !quiet && std::io::IsTerminal::is_terminal(&std::io::stdin());
        if lard::maybe_enable_for_english_setup(config, &config_path, interactive, quiet) {
            left_damaged = true;
        }
    }

    // Summary
    if !quiet {
        println!("\n---");
        if left_damaged {
            // Don't call a run that ended with an unusable model a success.
            println!("\x1b[33m⚠ Setup finished, but a required model is missing or needs replacing.\x1b[0m");
        } else {
            println!("\x1b[32m✓ Setup complete!\x1b[0m");
        }
    }

    // Show next steps unless --quiet or --no-post-install is passed
    if !quiet && !no_post_install {
        println!();
        println!("Next steps:");

        #[cfg(target_os = "macos")]
        {
            println!("  1. Install as app bundle (recommended):");
            println!("     voxtype setup app-bundle\n");
            println!("  2. Or run the interactive setup wizard:");
            println!("     voxtype setup macos\n");
            println!("Optional:");
            println!("  voxtype setup check             - Verify system configuration");
            println!("  voxtype setup model             - Download/switch whisper models");
            println!("  voxtype setup app-bundle --status - Check installation status");
        }

        #[cfg(not(target_os = "macos"))]
        {
            println!("  1. Set up a compositor keybinding to trigger recording:");
            println!(
                "     Example for Hyprland: bind = , XF86AudioRecord, exec, voxtype record toggle\n"
            );
            println!("  2. Start the daemon: voxtype daemon\n");
            println!("Optional:");
            println!("  voxtype doctor           - Verify system configuration");
            println!("  voxtype setup model      - Download/switch whisper models");
            println!("  voxtype setup systemd    - Install as systemd service");
            println!("  voxtype setup waybar     - Get Waybar integration config");
            println!("  voxtype setup compositor - Fix modifier key issues (Hyprland/Sway/River)");
        }
    }

    Ok(())
}

fn history_control_command(path: Option<&std::path::Path>, action: &str) -> Option<String> {
    let path = path?;
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    // Use the same POSIX single-quote escaping as meeting assistant commands.
    let quoted = path.to_str()?.replace('\'', "'\\''");
    Some(format!("voxtype --config '{quoted}' history {action}"))
}

/// The history guidance `voxtype setup check` prints for the caller's loaded
/// configuration, not live daemon state.
fn print_history_guidance(config: &Config, config_path: Option<&std::path::Path>) {
    println!("\nDictation History:");
    let action = if !config.history.enabled {
        print_info("History is off in this loaded configuration. Existing configs stay off until you enable it.");
        println!("       Enable History in the tray controls that daemon's own config.");
        "enable"
    } else if config.history.paused {
        print_info("History is paused in this loaded configuration.");
        "resume"
    } else {
        print_info("History is on in this loaded configuration; pause before sensitive dictation.");
        "pause"
    };
    if let Some(command) = history_control_command(config_path, action) {
        println!("       Run: {command}");
    } else {
        print_warning("Cannot print a safe command for the selected config path; use the same --config file for history controls.");
    }
    print_info("This describes the loaded configuration, not verified state of a live daemon. Daemon CLI/environment overrides can take precedence over saved settings.");
    print_info("History controls do not disable independent legacy logging or file output.");
    print_info("Focused-app exclusions cannot protect an unknown app. Pause before sensitive dictation, including browser-hosted password managers.");
}

/// `voxtype setup check`: the `voxtype doctor` report under its old name.
///
/// Always succeeds, as it always has, so scripts that run it for its output
/// keep working; `voxtype doctor` exits non-zero when a check errors.
pub async fn run_checks(
    config: &Config,
    config_path: Option<&std::path::Path>,
) -> anyhow::Result<()> {
    doctor::run_cli(config, config_path, false).await;
    print_history_guidance(config, config_path);
    Ok(())
}

#[cfg(test)]
mod tests {

    mod missing_engine {
        use super::super::{install_hint::Hint, missing_engine_lines};
        use crate::model_upgrade::InstallMethod;

        fn lines(hint: Hint) -> (String, String) {
            missing_engine_lines("Parakeet", "parakeet-tdt-0.6b-v3", "parakeet", &hint)
        }

        #[test]
        fn names_the_engine_and_the_feature() {
            let (problem, _) = lines(Hint::Rebuild {
                feature: Some("parakeet"),
            });
            assert_eq!(
                problem,
                "Parakeet model 'parakeet-tdt-0.6b-v3' needs the 'parakeet' feature, \
                 which this voxtype binary was built without"
            );
        }

        #[test]
        fn installed_variant_is_switched_to() {
            let (_, fix) = lines(Hint::Switch {
                command: "sudo voxtype setup onnx --enable",
            });
            assert_eq!(
                fix,
                "       To fix this, run `sudo voxtype setup onnx --enable`."
            );
        }

        #[test]
        fn aur_build_adds_the_variant() {
            let (_, fix) = lines(Hint::AurVariant {
                token: "onnx-avx2".into(),
            });
            assert!(
                fix.contains("VOXTYPE_VARIANTS=onnx-avx2 yay -S --rebuild voxtype-bin"),
                "{fix}"
            );
            assert!(!fix.contains("cargo"), "{fix}");
        }

        #[test]
        fn deb_and_rpm_reinstall_the_package() {
            let (_, fix) = lines(Hint::Reinstall {
                method: InstallMethod::Dpkg("voxtype".into()),
            });
            assert_eq!(
                fix,
                "       To fix this, reinstall the voxtype package \
                 (`sudo apt install --reinstall voxtype`)."
            );
            let (_, fix) = lines(Hint::Reinstall {
                method: InstallMethod::Rpm("voxtype".into()),
            });
            assert!(fix.contains("sudo dnf reinstall voxtype"), "{fix}");
        }

        #[test]
        fn nix_installs_another_flake_package() {
            let (_, fix) = lines(Hint::Nix {
                package: Some("onnx"),
                feature: Some("parakeet"),
            });
            assert!(fix.contains("voxtype.packages.${system}.onnx"), "{fix}");
            assert!(
                fix.contains("nix profile install github:peteonrails/voxtype#onnx"),
                "{fix}"
            );
            assert!(!fix.contains("cargo"), "{fix}");
        }

        #[test]
        fn only_a_source_build_is_told_to_rebuild() {
            let (_, fix) = lines(Hint::Rebuild {
                feature: Some("parakeet"),
            });
            assert_eq!(fix, "       To fix this, rebuild with --features parakeet.");
            for hint in [
                Hint::Switch {
                    command: "sudo voxtype setup onnx --enable",
                },
                Hint::AurVariant {
                    token: "onnx-avx2".into(),
                },
                Hint::Reinstall {
                    method: InstallMethod::Pacman("voxtype-bin".into()),
                },
                Hint::Nix {
                    package: Some("onnx"),
                    feature: Some("parakeet"),
                },
            ] {
                let (_, fix) = lines(hint);
                assert!(!fix.contains("--features"), "{fix}");
            }
        }
    }

    /// #507/#650: wtype needs zwp_virtual_keyboard_manager_v1, which KWin and
    /// Mutter do not implement, so being on Wayland is not enough.
    #[test]
    fn wtype_support_depends_on_the_compositor() {
        let cases = [
            ("Hyprland", true),
            ("sway", true),
            ("river", true),
            ("niri", true),
            ("KDE", false),
            ("plasma", false),
            ("GNOME", false),
            ("ubuntu:GNOME", false),
        ];
        for (desktop, expected) in cases {
            std::env::set_var("XDG_CURRENT_DESKTOP", desktop);
            assert_eq!(
                compositor_supports_virtual_keyboard(),
                expected,
                "wrong answer for XDG_CURRENT_DESKTOP={desktop}"
            );
        }
        std::env::remove_var("XDG_CURRENT_DESKTOP");
    }

    /// An unrecognised compositor is assumed to work: wlroots derivatives are
    /// numerous, and a wrong "unavailable" hides a driver that would have
    /// worked, while a wrong "available" still falls through the chain.
    #[test]
    fn unknown_compositor_is_assumed_capable() {
        std::env::set_var("XDG_CURRENT_DESKTOP", "some-new-wlroots-thing");
        assert!(compositor_supports_virtual_keyboard());
        std::env::remove_var("XDG_CURRENT_DESKTOP");
        assert!(
            compositor_supports_virtual_keyboard(),
            "unset must not disable"
        );
    }
    use super::*;
    use crate::config::{OutputConfig, OutputDriver, OutputMode};

    fn tool(name: &'static str, available: bool) -> OutputToolStatus {
        OutputToolStatus {
            name,
            installed: available,
            available,
            path: None,
            note: None,
        }
    }

    /// A Wayland box without eitype: what `detect_output_chain` reports here.
    fn wayland_status(wtype: bool) -> OutputChainStatus {
        OutputChainStatus {
            display_server: DisplayServer::Wayland,
            portal: tool("portal", false),
            wtype: tool("wtype", wtype),
            eitype: tool("eitype", false),
            dotool: tool("dotool", true),
            xdotool: tool("xdotool", false),
            kwtype: tool("kwtype", false),
            kwin_type: tool("kwin-type", false),
            wl_ime_type: tool("wl-ime-type", false),
            ydotool: tool("ydotool", false),
            ydotool_daemon: false,
            wl_copy: tool("wl-copy", true),
            xclip: tool("xclip", false),
            fcitx5: tool("fcitx5", false),
            osascript: tool("osascript", false),
            pbcopy: tool("pbcopy", false),
            primary_method: Some(if wtype { "wtype" } else { "dotool" }.to_string()),
        }
    }

    fn output(mode: OutputMode, order: Option<Vec<OutputDriver>>) -> OutputConfig {
        OutputConfig {
            mode,
            driver_order: order,
            ..OutputConfig::default()
        }
    }

    #[test]
    fn primary_method_follows_a_custom_driver_order() {
        // driver_order = ["wtype", "clipboard"] never uses dotool, even when
        // wtype is unavailable and dotool is installed.
        let cfg = output(
            OutputMode::Type,
            Some(vec![OutputDriver::Wtype, OutputDriver::Clipboard]),
        );
        assert_eq!(
            configured_primary_method(&wayland_status(true), &cfg).as_deref(),
            Some("wtype")
        );
        assert_eq!(
            configured_primary_method(&wayland_status(false), &cfg).as_deref(),
            Some("clipboard")
        );
    }

    #[test]
    fn primary_method_without_a_custom_order_keeps_detection() {
        let cfg = output(OutputMode::Type, None);
        assert_eq!(
            configured_primary_method(&wayland_status(false), &cfg).as_deref(),
            Some("dotool")
        );
    }

    #[test]
    fn wl_ime_type_is_detected_but_never_becomes_default_primary() {
        let wayland = build_output_chain(
            DisplayServer::Wayland,
            true,
            |tool| match tool {
                "wl-ime-type" => Some("/usr/bin/wl-ime-type".to_string()),
                "wl-copy" => Some("/usr/bin/wl-copy".to_string()),
                _ => None,
            },
            false,
        );
        assert!(wayland.wl_ime_type.installed);
        assert!(wayland.wl_ime_type.available);
        // Never selected unless explicitly opted in via driver_order.
        assert_eq!(wayland.primary_method.as_deref(), Some("clipboard"));

        let opt_in = output(
            OutputMode::Type,
            Some(vec![OutputDriver::WlImeType, OutputDriver::Clipboard]),
        );
        assert_eq!(
            configured_primary_method(&wayland, &opt_in).as_deref(),
            Some("wl-ime-type")
        );

        let x11 = build_output_chain(
            DisplayServer::X11,
            false,
            |tool| (tool == "wl-ime-type").then(|| "/usr/bin/wl-ime-type".to_string()),
            false,
        );
        assert!(x11.wl_ime_type.installed);
        assert!(!x11.wl_ime_type.available);
        assert_eq!(x11.wl_ime_type.note.as_deref(), Some("Wayland only"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn primary_method_names_the_native_driver_when_configured() {
        let cfg = output(OutputMode::Type, Some(vec![OutputDriver::Uinput]));
        assert_eq!(
            configured_primary_method(&wayland_status(false), &cfg).as_deref(),
            Some("uinput")
        );
    }

    #[test]
    fn primary_method_reports_the_configured_mode() {
        let status = wayland_status(true);
        let method = |mode| configured_primary_method(&status, &output(mode, None));
        assert_eq!(method(OutputMode::File).as_deref(), Some("file"));
        assert_eq!(method(OutputMode::Clipboard).as_deref(), Some("clipboard"));
        assert_eq!(method(OutputMode::Paste).as_deref(), Some("paste"));
    }

    #[test]
    fn paste_only_driver_order_reports_clipboard_not_the_default_chain() {
        let mut cfg = output(OutputMode::Type, Some(vec![OutputDriver::Hyprland]));
        assert_eq!(
            configured_primary_method(&wayland_status(true), &cfg).as_deref(),
            Some("clipboard")
        );
        cfg.fallback_to_clipboard = false;
        assert_eq!(
            configured_primary_method(&wayland_status(true), &cfg).as_deref(),
            Some("clipboard")
        );
        let empty = output(OutputMode::Type, Some(vec![]));
        assert_eq!(
            configured_primary_method(&wayland_status(false), &empty).as_deref(),
            Some("clipboard")
        );
    }

    #[test]
    fn primary_method_supports_paste_type_and_clipboard_on_macos() {
        let macos = build_output_chain(
            DisplayServer::MacOS,
            false,
            |t| matches!(t, "osascript" | "pbcopy").then(|| format!("/usr/bin/{t}")),
            false,
        );
        let method = |mode| configured_primary_method(&macos, &output(mode, None));
        assert_eq!(method(OutputMode::Type).as_deref(), Some("osascript"));
        assert_eq!(method(OutputMode::Paste).as_deref(), Some("paste"));
        assert_eq!(method(OutputMode::Clipboard).as_deref(), Some("clipboard"));

        let no_pbcopy = build_output_chain(DisplayServer::MacOS, false, |_| None, false);
        assert_eq!(
            configured_primary_method(&no_pbcopy, &output(OutputMode::Paste, None)),
            None
        );
    }

    #[test]
    fn exhausted_driver_order_uses_clipboard_only_when_fallback_is_on() {
        let mut cfg = output(OutputMode::Type, Some(vec![OutputDriver::Ydotool]));
        assert_eq!(
            configured_primary_method(&wayland_status(true), &cfg).as_deref(),
            Some("clipboard")
        );
        cfg.fallback_to_clipboard = false;
        assert_eq!(configured_primary_method(&wayland_status(true), &cfg), None);
    }

    /// `small` is in both the Whisper and SenseVoice tables. Whisper has to
    /// win, or `setup --download --model small` can never fetch Whisper small.
    #[test]
    fn whisper_wins_colliding_model_names() {
        assert!(model::is_sensevoice_model("small"));
        assert_eq!(
            classify_model_override("small").unwrap(),
            ModelKind::Whisper
        );
        assert_eq!(
            classify_model_override("small.en").unwrap(),
            ModelKind::Whisper
        );
        // Moonshine and Dolphin also use `base` as a short name.
        assert!(model::is_moonshine_model("base"));
        assert!(model::is_dolphin_model("base"));
        assert_eq!(classify_model_override("base").unwrap(), ModelKind::Whisper);
        assert_eq!(classify_model_override("tiny").unwrap(), ModelKind::Whisper);
    }

    /// The picker-only engines (#687) are reachable by their directory-form
    /// names, which is what `download_arg` advertises.
    #[test]
    fn picker_only_engines_classify_by_directory_name() {
        for (name, expected) in [
            ("moonshine-base", ModelKind::Moonshine),
            ("moonshine-tiny-ko", ModelKind::Moonshine),
            ("paraformer-zh", ModelKind::Paraformer),
            ("dolphin-base", ModelKind::Dolphin),
            ("omnilingual-300m", ModelKind::Omnilingual),
            ("cohere-transcribe-q4f16", ModelKind::Cohere),
            ("cohere-transcribe-fp16", ModelKind::Cohere),
            (
                "cohere-transcribe-03-2026-Q4_K_M.gguf",
                ModelKind::CohereGguf,
            ),
            ("parakeet-tdt-0.6b-v3-F16.gguf", ModelKind::ParakeetGguf),
            ("parakeet-tdt-0.6b-v3-Q8_0.gguf", ModelKind::ParakeetGguf),
        ] {
            assert_eq!(classify_model_override(name).unwrap(), expected, "{}", name);
        }
    }

    /// `run_setup` unwraps a route's `dir_name` and `config_value` for any
    /// name the classifier accepted, so every advertised argument must
    /// resolve through its route without panicking.
    #[test]
    fn every_routed_engine_resolves_names_for_its_catalog() {
        for engine in [
            "moonshine",
            "paraformer",
            "dolphin",
            "omnilingual",
            "cohere",
        ] {
            for model in crate::model_catalog::model_catalog(engine) {
                if engine == "cohere" && model.ends_with(".gguf") {
                    continue; // GGUF uses the single-file setup branch below.
                }
                let arg = crate::model_catalog::download_arg(engine, model).unwrap();
                let kind = classify_model_override(&arg).unwrap();
                let route = onnx_setup_route(kind)
                    .unwrap_or_else(|| panic!("no setup route for {} '{}'", engine, arg));
                assert_eq!(route.engine, engine, "{}", arg);
                assert!(
                    (route.dir_name)(&arg).is_some(),
                    "{} '{}' has no directory name",
                    engine,
                    arg
                );
                assert!(
                    (route.config_value)(&arg).is_some(),
                    "{} '{}' has no config value",
                    engine,
                    arg
                );
            }
        }
    }

    #[test]
    fn sensevoice_models_stay_reachable_under_their_directory_name() {
        assert_eq!(
            classify_model_override("sensevoice-small").unwrap(),
            ModelKind::SenseVoice
        );
        assert_eq!(
            classify_model_override("sensevoice-small-fp32").unwrap(),
            ModelKind::SenseVoice
        );
        // `small-fp32` doesn't collide with anything, so the short form works.
        assert_eq!(
            classify_model_override("small-fp32").unwrap(),
            ModelKind::SenseVoice
        );
        assert_eq!(
            model::sensevoice_dir_name("sensevoice-small"),
            Some("sensevoice-small")
        );
    }

    #[test]
    fn parakeet_models_classify_as_parakeet() {
        let name = model::valid_parakeet_model_names()[0];
        assert_eq!(
            classify_model_override(name).unwrap(),
            ModelKind::Parakeet,
            "{}",
            name
        );
    }

    /// Whatever `voxtype info models` advertises as a download argument has to
    /// fetch that engine's model, not a same-named model from another engine.
    ///
    /// This is the invariant a GUI depends on: it lists models from
    /// `info models --json` and hands `download_arg` straight to
    /// `setup --download --model`. SenseVoice is the reason the field exists —
    /// its catalog names (`small`) are Whisper model names too.
    #[test]
    fn advertised_download_args_resolve_to_their_own_engine() {
        for engine in crate::model_catalog::CATALOG_ENGINES {
            for model in crate::model_catalog::model_catalog(engine) {
                let Some(arg) = crate::model_catalog::download_arg(engine, model) else {
                    continue;
                };
                let expected = match *engine {
                    "whisper" => ModelKind::Whisper,
                    "parakeet" if model.ends_with(".gguf") => ModelKind::ParakeetGguf,
                    "parakeet" => ModelKind::Parakeet,
                    "sensevoice" => ModelKind::SenseVoice,
                    "moonshine" => ModelKind::Moonshine,
                    "paraformer" => ModelKind::Paraformer,
                    "dolphin" => ModelKind::Dolphin,
                    "omnilingual" => ModelKind::Omnilingual,
                    "cohere" if model.ends_with(".gguf") => ModelKind::CohereGguf,
                    "cohere" => ModelKind::Cohere,
                    "openvino" => ModelKind::OpenVino,
                    "gguf" => ModelKind::Gguf,
                    "tinyasr" => ModelKind::TinyAsr,
                    other => panic!(
                        "'{}' advertises a download argument but run_setup has no branch for it",
                        other
                    ),
                };
                let got = classify_model_override(&arg).unwrap_or_else(|e| {
                    panic!("{} model '{}' advertises '{}': {}", engine, model, arg, e)
                });
                assert_eq!(
                    got, expected,
                    "{} model '{}' advertises '{}', which downloads a {:?} model",
                    engine, model, arg, got
                );
            }
        }
    }

    /// A plain model name must fetch that exact model. Quantized variants are
    /// separate catalog entries, never aliases reached by a plain name.
    #[test]
    fn quantized_variants_are_distinct_entries_not_aliases() {
        let names = model::valid_parakeet_model_names();
        assert!(names.contains(&"parakeet-tdt-0.6b-v2"), "{:?}", names);
        assert!(names.contains(&"parakeet-tdt-0.6b-v2-int8"), "{:?}", names);

        for name in &names {
            // A registry entry keyed by the catalog name is what makes the
            // files land in a directory of that name.
            assert!(
                !model::expected_file_names("parakeet", name).is_empty(),
                "no registry entry for '{}'",
                name
            );
            assert_eq!(
                crate::model_catalog::model_dir_name("parakeet", name),
                *name,
                "'{}' would install under a different directory",
                name
            );
        }

        assert_ne!(
            model::expected_file_names("parakeet", "parakeet-tdt-0.6b-v2"),
            model::expected_file_names("parakeet", "parakeet-tdt-0.6b-v2-int8"),
            "plain and int8 must not share a file list"
        );
    }

    /// Moonshine and SenseVoice keep short config values while their files
    /// live under a prefixed directory. Looking in the wrong place made
    /// installed models report as missing.
    #[test]
    fn short_config_names_map_to_prefixed_directories() {
        assert_eq!(
            crate::model_catalog::model_dir_name("moonshine", "base"),
            "moonshine-base"
        );
        assert_eq!(
            crate::model_catalog::model_dir_name("sensevoice", "small"),
            "sensevoice-small"
        );
        // Engines whose catalog names are already directory names.
        assert_eq!(
            crate::model_catalog::model_dir_name("dolphin", "dolphin-base"),
            "dolphin-base"
        );
    }

    /// A name no engine claims must fail rather than fall through to whisper,
    /// where it would become a download for a nonexistent file.
    #[test]
    fn unknown_model_names_are_rejected() {
        let err = classify_model_override("gargantuan-v9")
            .expect_err("unknown model should be an error")
            .to_string();
        assert!(err.contains("Unknown model 'gargantuan-v9'"), "{}", err);
        assert!(err.contains("large-v3-turbo"), "{}", err);
    }

    #[test]
    fn own_appimage_path_matches_when_exe_inside_appdir() {
        let tmp = tempfile::tempdir().unwrap();
        let appdir = tmp.path().join("mount");
        let exe = appdir.join("usr/bin/voxtype");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"").unwrap();

        let appimage = tmp.path().join("voxtype-2.0.0-x86_64.AppImage");
        assert_eq!(
            own_appimage_path_from(
                Some(appimage.to_str().unwrap()),
                Some(appdir.to_str().unwrap()),
                Some(&exe),
            ),
            Some(appimage.clone())
        );
        assert_eq!(
            own_appimage_path(
                Some(appimage.to_str().unwrap()),
                Some(appdir.to_str().unwrap()),
                Some(&exe),
            )
            .as_deref(),
            Some(appimage.to_str().unwrap())
        );
    }

    #[test]
    fn own_appimage_path_ignores_missing_or_empty_env_vars() {
        let exe = std::path::Path::new("/tmp/.mount_vox/usr/bin/voxtype");
        assert_eq!(
            own_appimage_path_from(None, Some("/tmp/.mount_vox"), Some(exe)),
            None
        );
        assert_eq!(
            own_appimage_path_from(Some(""), Some("/tmp/.mount_vox"), Some(exe)),
            None
        );
        assert_eq!(
            own_appimage_path_from(Some("/a.AppImage"), None, Some(exe)),
            None
        );
        assert_eq!(
            own_appimage_path_from(Some("/a.AppImage"), Some(""), Some(exe)),
            None
        );
        assert_eq!(
            own_appimage_path_from(Some("/a.AppImage"), Some("/tmp/.mount_vox"), None),
            None
        );
    }

    #[test]
    fn own_appimage_path_ignores_inherited_foreign_appimage() {
        let tmp = tempfile::tempdir().unwrap();
        let foreign_appdir = tmp.path().join("electron_mount");
        std::fs::create_dir_all(&foreign_appdir).unwrap();
        let voxtype_exe = tmp.path().join("usr/bin/voxtype");
        std::fs::create_dir_all(voxtype_exe.parent().unwrap()).unwrap();
        std::fs::write(&voxtype_exe, b"").unwrap();

        assert_eq!(
            own_appimage_path_from(
                Some("/opt/Cursor.AppImage"),
                Some(foreign_appdir.to_str().unwrap()),
                Some(&voxtype_exe),
            ),
            None
        );
    }

    #[test]
    fn persistent_exe_path_falls_back_to_current_exe_when_foreign_appimage_inherited() {
        static APPIMAGE_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = APPIMAGE_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev_appimage = std::env::var_os("APPIMAGE");
        let prev_appdir = std::env::var_os("APPDIR");

        let tmp = tempfile::tempdir().unwrap();
        std::env::set_var("APPIMAGE", "/opt/ForeignEditor.AppImage");
        std::env::set_var("APPDIR", tmp.path());

        assert!(!is_running_in_own_appimage());
        assert_eq!(
            persistent_exe_path().unwrap(),
            std::env::current_exe().unwrap()
        );

        match prev_appimage {
            Some(v) => std::env::set_var("APPIMAGE", v),
            None => std::env::remove_var("APPIMAGE"),
        }
        match prev_appdir {
            Some(v) => std::env::set_var("APPDIR", v),
            None => std::env::remove_var("APPDIR"),
        }
    }

    #[test]
    fn exe_prefix_from_handles_bin_and_lib_voxtype() {
        assert_eq!(
            exe_prefix_from(std::path::Path::new("/tmp/.mount_vox/usr/bin/voxtype")),
            Some(std::path::PathBuf::from("/tmp/.mount_vox/usr"))
        );
        assert_eq!(
            exe_prefix_from(std::path::Path::new(
                "/tmp/.mount_vox/usr/lib/voxtype/voxtype-osd-quickshell"
            )),
            Some(std::path::PathBuf::from("/tmp/.mount_vox/usr"))
        );
        assert_eq!(
            exe_prefix_from(std::path::Path::new(
                "/usr/lib64/voxtype/voxtype-meetings-gtk4"
            )),
            Some(std::path::PathBuf::from("/usr"))
        );
        assert_eq!(
            exe_prefix_from(std::path::Path::new("/home/user/src/target/debug/voxtype")),
            None
        );
        assert_eq!(
            exe_prefix_from(std::path::Path::new("/usr/lib/other/voxtype")),
            None
        );
    }

    #[test]
    fn apply_portal_driver_order_updates_new_config_templates() {
        for omarchy in [false, true] {
            let template = crate::config::generated_config_content(omarchy);
            let out = apply_portal_driver_order(&template);
            assert!(
                out.contains("\ndriver_order = [\"portal\"]\n"),
                "omarchy={omarchy}"
            );
            let parsed: Config = toml::from_str(&out).expect("portal config must be valid TOML");
            #[cfg(feature = "portal")]
            assert_eq!(
                parsed.output.driver_order,
                Some(vec![crate::config::OutputDriver::Portal])
            );
            let _ = parsed;
        }

        let minimal = "[output]\ntype_delay_ms = 0\n";
        let out = apply_portal_driver_order(minimal);
        let parsed: Config = toml::from_str(&out).expect("minimal portal config must parse");
        #[cfg(feature = "portal")]
        assert_eq!(
            parsed.output.driver_order,
            Some(vec![crate::config::OutputDriver::Portal])
        );
        let _ = parsed;
    }

    #[test]
    fn should_auto_configure_portal_requires_gnome_kde_wayland_no_typers_and_portal() {
        assert!(should_auto_configure_portal(
            DisplayServer::Wayland,
            false,
            false,
            true
        ));
        assert!(!should_auto_configure_portal(
            DisplayServer::Wayland,
            true,
            false,
            true
        ));
        assert!(!should_auto_configure_portal(
            DisplayServer::Wayland,
            false,
            true,
            true
        ));
        assert!(!should_auto_configure_portal(
            DisplayServer::Wayland,
            false,
            false,
            false
        ));
        assert!(!should_auto_configure_portal(
            DisplayServer::X11,
            false,
            false,
            true
        ));
    }
}
