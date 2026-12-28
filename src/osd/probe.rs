//! Availability probe for `voxtype osd preview --probe`.
//!
//! Answers "can an OSD sample be shown on this system, and if not, why not"
//! for each frontend, so the settings app and the command line can explain a
//! missing sample instead of failing silently.
//!
//! Detection ([`Environment::detect`]) is kept apart from the decision
//! ([`probe`]), which is a pure function of an [`Environment`], so tests
//! cover each failure without a compositor, installed binaries or
//! Quickshell. Which frontend a sample uses is decided by
//! [`super::preview::resolve_frontend`], the same function the preview runs,
//! with the environment standing in for the system.
//!
//! Layer-shell support is read from the compositor's Wayland registry over a
//! raw socket. The wire format needed for that (`wl_display.get_registry`,
//! `wl_display.sync`, and the `wl_registry.global` event) is small, and doing
//! it here keeps the optional Wayland client crates out of the main binary.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::config::OsdFrontend;
use super::frontend::{OsdProbe, SystemProbe, QUICKSHELL_PROGRAMS};

/// Wayland global that every OSD frontend needs to place an overlay.
pub const LAYER_SHELL_INTERFACE: &str = "zwlr_layer_shell_v1";

const SHELL_FILE: &str = "shell.qml";
const SHELL_SUBDIR: &str = "voxtype/quickshell";
/// Present in `shell.qml` from the release that added the preview on. An
/// installed QML tree without it shows the live daemon state, not a sample.
const PREVIEW_QML_MARKER: &str = "VOXTYPE_OSD_PREVIEW";
const WAYLAND_TIMEOUT: Duration = Duration::from_secs(2);

/// The frontends a sample can use, in report order.
const FRONTENDS: [OsdFrontend; 3] = [
    OsdFrontend::Quickshell,
    OsdFrontend::Gtk4,
    OsdFrontend::Native,
];

/// What the probe found out about the compositor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayerShell {
    /// `WAYLAND_DISPLAY` is unset or names a socket that does not exist.
    NoWayland,
    /// The socket exists but the registry could not be read.
    Unreachable(String),
    /// The compositor does not advertise `zwlr_layer_shell_v1`.
    Absent,
    /// The compositor advertises `zwlr_layer_shell_v1`.
    Present,
}

/// Installed Voxtype Quickshell files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QmlTree {
    Missing,
    /// Installed by a release from before the preview: it cannot show one.
    Outdated(PathBuf),
    Current(PathBuf),
}

/// Everything the decision needs from the machine.
#[derive(Debug, Clone)]
pub struct Environment {
    /// Voxtype's own OSD binaries that were found, by name.
    pub binaries: BTreeMap<String, PathBuf>,
    /// `qs` or `quickshell` is on `PATH`.
    pub quickshell_program: bool,
    /// Shared libraries `voxtype-osd-gtk4` needs that do not load.
    pub gtk4_missing_libraries: Vec<String>,
    pub layer_shell: LayerShell,
    pub qml: QmlTree,
}

impl Environment {
    /// Inspect the real machine.
    pub fn detect() -> Self {
        let system = SystemProbe;
        let binaries: BTreeMap<String, PathBuf> = FRONTENDS
            .iter()
            .filter_map(|f| {
                let name = f.binary_name();
                system
                    .find_voxtype_binary(name)
                    .map(|path| (name.to_string(), path))
            })
            .collect();
        let gtk4_missing_libraries = binaries
            .get(OsdFrontend::Gtk4.binary_name())
            .map(|path| system.missing_libraries(path))
            .unwrap_or_default();
        Self {
            binaries,
            quickshell_program: QUICKSHELL_PROGRAMS.iter().any(|p| system.on_path(p)),
            gtk4_missing_libraries,
            layer_shell: detect_layer_shell(),
            qml: find_qml_tree(),
        }
    }
}

/// The environment answers the same questions the real system does, so the
/// preview's own frontend choice can be replayed against it.
impl OsdProbe for Environment {
    fn find_voxtype_binary(&self, name: &str) -> Option<PathBuf> {
        self.binaries.get(name).cloned()
    }
    fn on_path(&self, name: &str) -> bool {
        QUICKSHELL_PROGRAMS.contains(&name) && self.quickshell_program
    }
    fn wayland_session(&self) -> bool {
        !matches!(self.layer_shell, LayerShell::NoWayland)
    }
    fn layer_shell_supported(&self) -> bool {
        !matches!(self.layer_shell, LayerShell::Absent)
    }
    fn display_present(&self) -> bool {
        self.wayland_session()
    }
    fn missing_libraries(&self, binary: &Path) -> Vec<String> {
        let gtk4 = self.binaries.get(OsdFrontend::Gtk4.binary_name());
        if gtk4.is_some_and(|p| p == binary) {
            self.gtk4_missing_libraries.clone()
        } else {
            Vec::new()
        }
    }
}

fn qml_tree_candidates_with(
    env_path: Option<&str>,
    xdg_data_home: Option<&str>,
    home: Option<&Path>,
    exe: Option<&Path>,
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(env_path) = env_path.filter(|s| !s.is_empty()) {
        let p = PathBuf::from(env_path);
        if p.file_name().is_some_and(|n| n == SHELL_FILE) {
            candidates.extend(p.parent().map(Path::to_path_buf));
        } else {
            candidates.push(p);
        }
    }
    if let Some(xdg) = xdg_data_home.filter(|s| !s.is_empty()) {
        candidates.push(PathBuf::from(xdg).join(SHELL_SUBDIR));
    }
    if let Some(home) = home {
        candidates.push(home.join(".local/share").join(SHELL_SUBDIR));
    }
    if let Some(prefix) = exe
        .and_then(crate::setup::exe_prefix_from)
        .filter(|p| p != Path::new("/usr"))
    {
        candidates.push(prefix.join("share").join(SHELL_SUBDIR));
    }
    candidates.push(PathBuf::from("/usr/share").join(SHELL_SUBDIR));
    candidates
}

/// Mirrors `resolve_shell_dir` in `voxtype-osd-quickshell`, minus its
/// run-from-the-repo-root convenience.
fn find_qml_tree() -> QmlTree {
    let has_shell = |dir: &Path| dir.join(SHELL_FILE).is_file();
    let env_path = std::env::var("VOXTYPE_OSD_QML_PATH").ok();
    let xdg_data_home = std::env::var("XDG_DATA_HOME").ok();
    let home = dirs::home_dir();
    let exe = std::env::current_exe().ok();
    let candidates = qml_tree_candidates_with(
        env_path.as_deref(),
        xdg_data_home.as_deref(),
        home.as_deref(),
        exe.as_deref(),
    );
    match candidates.into_iter().find(|d| has_shell(d)) {
        None => QmlTree::Missing,
        Some(dir) => classify_qml_tree(dir),
    }
}

fn classify_qml_tree(dir: PathBuf) -> QmlTree {
    let current = std::fs::read_to_string(dir.join(SHELL_FILE))
        .is_ok_and(|text| text.contains(PREVIEW_QML_MARKER));
    if current {
        QmlTree::Current(dir)
    } else {
        QmlTree::Outdated(dir)
    }
}

fn detect_layer_shell() -> LayerShell {
    let Some(display) = std::env::var_os("WAYLAND_DISPLAY").filter(|d| !d.is_empty()) else {
        return LayerShell::NoWayland;
    };
    let display = PathBuf::from(display);
    let socket = if display.is_absolute() {
        display
    } else {
        match std::env::var_os("XDG_RUNTIME_DIR") {
            Some(dir) => PathBuf::from(dir).join(display),
            None => return LayerShell::NoWayland,
        }
    };
    probe_layer_shell_at(&socket)
}

/// Read the registry of the Wayland compositor listening on `socket` and
/// report whether it offers layer-shell.
pub fn probe_layer_shell_at(socket: &Path) -> LayerShell {
    if !socket.exists() {
        return LayerShell::NoWayland;
    }
    match registry_interfaces(socket) {
        Ok(interfaces) if interfaces.iter().any(|i| i == LAYER_SHELL_INTERFACE) => {
            LayerShell::Present
        }
        Ok(_) => LayerShell::Absent,
        Err(e) => LayerShell::Unreachable(e),
    }
}

/// Object ids used on the connection. The display is always id 1.
const DISPLAY_ID: u32 = 1;
const REGISTRY_ID: u32 = 2;
const CALLBACK_ID: u32 = 3;

fn registry_interfaces(socket: &Path) -> Result<Vec<String>, String> {
    let mut stream = UnixStream::connect(socket).map_err(|e| format!("connect failed: {e}"))?;
    stream
        .set_write_timeout(Some(WAYLAND_TIMEOUT))
        .map_err(|e| e.to_string())?;

    // wl_display.get_registry(new_id) is opcode 1, wl_display.sync(new_id) is
    // opcode 0. Each message is a 12-byte header plus the new id.
    let mut request = Vec::with_capacity(24);
    for (opcode, new_id) in [(1u32, REGISTRY_ID), (0u32, CALLBACK_ID)] {
        request.extend_from_slice(&DISPLAY_ID.to_ne_bytes());
        request.extend_from_slice(&((12u32 << 16) | opcode).to_ne_bytes());
        request.extend_from_slice(&new_id.to_ne_bytes());
    }
    stream
        .write_all(&request)
        .map_err(|e| format!("write failed: {e}"))?;

    let deadline = Instant::now() + WAYLAND_TIMEOUT;
    let mut pending: Vec<u8> = Vec::new();
    let mut interfaces = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        // Drain every complete message already buffered.
        while pending.len() >= 8 {
            let object = u32::from_ne_bytes(pending[0..4].try_into().unwrap());
            let word = u32::from_ne_bytes(pending[4..8].try_into().unwrap());
            let (size, opcode) = ((word >> 16) as usize, (word & 0xffff) as u16);
            if size < 8 {
                return Err("malformed message from the compositor".into());
            }
            if pending.len() < size {
                break;
            }
            let body: Vec<u8> = pending[8..size].to_vec();
            pending.drain(..size);
            match (object, opcode) {
                (DISPLAY_ID, 0) => return Err("the compositor reported a protocol error".into()),
                (REGISTRY_ID, 0) => {
                    if let Some(name) = parse_global_interface(&body) {
                        interfaces.push(name);
                    }
                }
                // wl_callback.done: the compositor has sent every global.
                (CALLBACK_ID, 0) => return Ok(interfaces),
                _ => {}
            }
        }

        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("timed out reading the compositor's registry".into());
        }
        stream
            .set_read_timeout(Some(remaining))
            .map_err(|e| e.to_string())?;
        match stream.read(&mut chunk) {
            Ok(0) => return Err("the compositor closed the connection".into()),
            Ok(n) => pending.extend_from_slice(&chunk[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                return Err("timed out reading the compositor's registry".into())
            }
            Err(e) => return Err(format!("read failed: {e}")),
        }
    }
}

/// `wl_registry.global`: name (u32), interface (length-prefixed, NUL
/// terminated, padded to 4 bytes), version (u32).
fn parse_global_interface(body: &[u8]) -> Option<String> {
    let len = u32::from_ne_bytes(body.get(4..8)?.try_into().ok()?) as usize;
    let text = body.get(8..8usize.checked_add(len)?)?;
    let text = text.strip_suffix(&[0])?;
    String::from_utf8(text.to_vec()).ok()
}

/// Result for one frontend.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FrontendProbe {
    pub name: &'static str,
    pub binary: &'static str,
    pub available: bool,
    pub binary_present: bool,
    pub layer_shell: bool,
    /// Only reported for the Quickshell frontend: `qs` and an up-to-date
    /// installed QML tree are both present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quickshell_available: Option<bool>,
    /// Empty when `available`.
    pub reason: String,
    /// Empty when `available`.
    pub remedy: String,
}

/// Wayland session facts shared by every frontend.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SessionProbe {
    pub wayland: bool,
    pub layer_shell: bool,
    pub detail: String,
}

/// Full probe result: the JSON document printed by `--probe --json`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ProbeReport {
    /// Whether `voxtype osd preview` can show a sample right now.
    pub available: bool,
    /// Empty when `available`.
    pub reason: String,
    /// Empty when `available`.
    pub remedy: String,
    /// The frontend asked for: `--frontend`, else `[osd] frontend` after
    /// `VOXTYPE_OSD_FRONTEND`.
    pub preferred_frontend: &'static str,
    /// The frontend a sample would use, if any.
    pub preview_frontend: Option<&'static str>,
    pub session: SessionProbe,
    pub frontends: Vec<FrontendProbe>,
}

fn install_remedy(frontend: OsdFrontend) -> &'static str {
    match frontend {
        OsdFrontend::Gtk4 => "Install the GTK4 OSD frontend (voxtype-osd-gtk4), which ships with the Voxtype packages.",
        OsdFrontend::Native => "Install the native OSD frontend (voxtype-osd-native), which ships with the Voxtype packages.",
        OsdFrontend::Quickshell | OsdFrontend::Auto => "Install the Quickshell OSD launcher (voxtype-osd-quickshell), which ships with the Voxtype packages.",
    }
}

/// Why the compositor cannot host an overlay, as `(reason, remedy)`, or
/// `None` when it can.
fn session_problem(layer_shell: &LayerShell) -> Option<(String, String)> {
    match layer_shell {
        LayerShell::Present => None,
        LayerShell::NoWayland => Some((
            "No Wayland session was found, and every OSD frontend draws as a Wayland overlay.".into(),
            "Run Voxtype inside a Wayland session (Hyprland, Sway, niri, River, KDE Plasma and similar).".into(),
        )),
        LayerShell::Unreachable(why) => Some((
            format!("The Wayland compositor could not be queried ({why})."),
            "Check that WAYLAND_DISPLAY and XDG_RUNTIME_DIR match the running compositor, then try again.".into(),
        )),
        LayerShell::Absent => Some((
            "The compositor does not support the layer-shell protocol (zwlr_layer_shell_v1), which every OSD frontend needs for an overlay.".into(),
            "Use a compositor with layer-shell support (Hyprland, Sway, niri, River, KDE Plasma and others). GNOME does not provide it.".into(),
        )),
    }
}

fn frontend_problem(env: &Environment, frontend: OsdFrontend) -> Option<(String, String)> {
    let binary = frontend.binary_name();
    // Session problems come first: they apply to every frontend and
    // installing more software does not fix them.
    if let Some(problem) = session_problem(&env.layer_shell) {
        return Some(problem);
    }
    if !env.binaries.contains_key(binary) {
        return Some((
            format!("{binary} was not found next to voxtype or on PATH."),
            install_remedy(frontend).into(),
        ));
    }
    match frontend {
        OsdFrontend::Quickshell => {
            if !env.quickshell_program {
                return Some((
                    "Quickshell (`qs`) was not found on PATH.".into(),
                    "Install Quickshell from your distribution's package manager.".into(),
                ));
            }
            match &env.qml {
                QmlTree::Missing => Some((
                    "The Voxtype Quickshell files are not installed.".into(),
                    "Run `voxtype setup quickshell`.".into(),
                )),
                QmlTree::Outdated(dir) => Some((
                    format!(
                        "The Voxtype Quickshell files in {} are from an older release and cannot show a sample.",
                        dir.display()
                    ),
                    "Run `voxtype setup quickshell --force` to update them.".into(),
                )),
                QmlTree::Current(_) => None,
            }
        }
        OsdFrontend::Gtk4 => env.gtk4_missing_libraries.first().map(|lib| {
            let name = lib.split(".so").next().unwrap_or(lib);
            (
                format!("voxtype-osd-gtk4 is installed but {name} is missing."),
                format!("Install {name} from your distribution's package manager."),
            )
        }),
        OsdFrontend::Native | OsdFrontend::Auto => None,
    }
}

fn probe_frontend(env: &Environment, frontend: OsdFrontend) -> FrontendProbe {
    let problem = frontend_problem(env, frontend);
    let quickshell_available = (frontend == OsdFrontend::Quickshell)
        .then_some(env.quickshell_program && matches!(env.qml, QmlTree::Current(_)));
    let available = problem.is_none();
    let (reason, remedy) = problem.unwrap_or_default();
    FrontendProbe {
        name: frontend.as_str(),
        binary: frontend.binary_name(),
        available,
        binary_present: env.binaries.contains_key(frontend.binary_name()),
        layer_shell: env.layer_shell == LayerShell::Present,
        quickshell_available,
        reason,
        remedy,
    }
}

/// Decide, from `env`, whether each frontend, and a sample of `preferred`,
/// can be shown.
pub fn probe(env: &Environment, preferred: OsdFrontend) -> ProbeReport {
    let frontends: Vec<FrontendProbe> = FRONTENDS
        .into_iter()
        .map(|f| probe_frontend(env, f))
        .collect();

    // The frontend `voxtype osd preview` itself would pick, or for `auto`
    // with nothing usable, Quickshell, which is what auto prefers.
    let chosen = super::preview::resolve_frontend(preferred, env)
        .ok()
        .map(|(f, _)| f);
    let explained = chosen.unwrap_or(match preferred {
        OsdFrontend::Auto => OsdFrontend::Quickshell,
        explicit => explicit,
    });
    let entry = frontends
        .iter()
        .find(|p| p.name == explained.as_str())
        .expect("every frontend is probed");

    let session = SessionProbe {
        wayland: !matches!(
            env.layer_shell,
            LayerShell::NoWayland | LayerShell::Unreachable(_)
        ),
        layer_shell: env.layer_shell == LayerShell::Present,
        detail: match &env.layer_shell {
            LayerShell::NoWayland => "no Wayland session".to_string(),
            LayerShell::Unreachable(why) => format!("compositor not queryable: {why}"),
            LayerShell::Absent => "Wayland compositor without layer-shell".to_string(),
            LayerShell::Present => "Wayland compositor with layer-shell".to_string(),
        },
    };

    ProbeReport {
        available: chosen.is_some() && entry.available,
        reason: entry.reason.clone(),
        remedy: entry.remedy.clone(),
        preferred_frontend: preferred.as_str(),
        preview_frontend: chosen.map(OsdFrontend::as_str),
        session,
        frontends,
    }
}

/// Human-readable rendering of a report.
pub fn format_text(report: &ProbeReport) -> String {
    let mut out = String::new();
    out.push_str("OSD sample availability\n");
    out.push_str(&format!("  Session:   {}\n", report.session.detail));
    out.push_str(&format!("  Preferred: {}\n", report.preferred_frontend));
    if report.available {
        out.push_str(&format!(
            "  Sample:    available ({})\n",
            report.preview_frontend.unwrap_or("none")
        ));
    } else {
        out.push_str(&format!(
            "  Sample:    not available\n    {}\n",
            report.reason
        ));
        out.push_str(&format!("    Fix: {}\n", report.remedy));
    }
    out.push_str("\nFrontends\n");
    for f in &report.frontends {
        if f.available {
            out.push_str(&format!("  {:<11} available\n", f.name));
        } else {
            out.push_str(&format!("  {:<11} not available\n", f.name));
            out.push_str(&format!("    {}\n", f.reason));
            out.push_str(&format!("    Fix: {}\n", f.remedy));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    const ALL: &[&str] = &[
        "voxtype-osd-gtk4",
        "voxtype-osd-native",
        "voxtype-osd-quickshell",
    ];

    fn env_with(binaries: &[&str], layer_shell: LayerShell) -> Environment {
        Environment {
            binaries: binaries
                .iter()
                .map(|b| (b.to_string(), PathBuf::from("/usr/bin").join(b)))
                .collect(),
            quickshell_program: true,
            gtk4_missing_libraries: Vec::new(),
            layer_shell,
            qml: QmlTree::Current(PathBuf::from("/usr/share/voxtype/quickshell")),
        }
    }

    fn frontend<'a>(report: &'a ProbeReport, name: &str) -> &'a FrontendProbe {
        report.frontends.iter().find(|f| f.name == name).unwrap()
    }

    #[test]
    fn everything_installed_is_available() {
        let report = probe(&env_with(ALL, LayerShell::Present), OsdFrontend::Auto);
        assert!(report.available);
        assert_eq!(report.preview_frontend, Some("quickshell"));
        assert!(report.reason.is_empty() && report.remedy.is_empty());
        assert!(report.frontends.iter().all(|f| f.available));
    }

    #[test]
    fn no_wayland_session_comes_before_missing_binaries() {
        let report = probe(&env_with(&[], LayerShell::NoWayland), OsdFrontend::Gtk4);
        assert!(!report.available);
        assert!(report.reason.contains("No Wayland session"));
        assert!(!report.session.wayland);
        for f in &report.frontends {
            assert!(f.reason.contains("No Wayland session"), "{}", f.name);
        }
    }

    #[test]
    fn compositor_without_layer_shell_names_gnome() {
        let report = probe(&env_with(ALL, LayerShell::Absent), OsdFrontend::Gtk4);
        assert!(!report.available);
        assert!(report.reason.contains("layer-shell"));
        assert!(report.remedy.contains("GNOME"));
        assert!(report.session.wayland);
        assert!(!report.session.layer_shell);
    }

    #[test]
    fn unreachable_compositor_is_reported() {
        let env = env_with(ALL, LayerShell::Unreachable("connect failed".into()));
        let report = probe(&env, OsdFrontend::Gtk4);
        assert!(!report.available);
        assert!(report.reason.contains("connect failed"));
    }

    #[test]
    fn an_explicit_frontend_that_is_missing_is_not_substituted() {
        let env = env_with(&["voxtype-osd-native"], LayerShell::Present);
        let report = probe(&env, OsdFrontend::Gtk4);
        assert!(!report.available);
        assert_eq!(report.preview_frontend, None);
        assert!(report.reason.contains("voxtype-osd-gtk4 was not found"));
        assert!(report.remedy.contains("Install the GTK4 OSD"));
        assert!(frontend(&report, "native").available);
    }

    #[test]
    fn auto_falls_back_like_the_daemon() {
        let mut env = env_with(ALL, LayerShell::Present);
        env.quickshell_program = false;
        let report = probe(&env, OsdFrontend::Auto);
        assert!(report.available);
        assert_eq!(report.preview_frontend, Some("gtk4"));
        let qs = frontend(&report, "quickshell");
        assert!(!qs.available);
        assert_eq!(qs.quickshell_available, Some(false));
        assert!(qs.reason.contains("`qs`"));
    }

    #[test]
    fn auto_with_nothing_installed_explains_quickshell() {
        let report = probe(&env_with(&[], LayerShell::Present), OsdFrontend::Auto);
        assert!(!report.available);
        assert_eq!(report.preview_frontend, None);
        assert!(report.reason.contains("voxtype-osd-quickshell"));
    }

    #[test]
    fn missing_or_outdated_qml_is_explained() {
        let mut env = env_with(ALL, LayerShell::Present);
        env.qml = QmlTree::Missing;
        let report = probe(&env, OsdFrontend::Quickshell);
        assert!(!report.available);
        assert!(report.remedy.contains("voxtype setup quickshell"));

        env.qml = QmlTree::Outdated(PathBuf::from("/home/u/.local/share/voxtype/quickshell"));
        let report = probe(&env, OsdFrontend::Quickshell);
        assert!(!report.available);
        assert!(report.reason.contains("older release"));
        assert!(report.remedy.contains("--force"));
    }

    #[test]
    fn missing_gtk4_layer_shell_library_is_explained() {
        let mut env = env_with(&["voxtype-osd-gtk4"], LayerShell::Present);
        env.gtk4_missing_libraries = vec!["libgtk4-layer-shell.so.0".into()];
        let report = probe(&env, OsdFrontend::Gtk4);
        assert!(!report.available);
        assert!(report.reason.contains("libgtk4-layer-shell"));
    }

    #[test]
    fn qml_tree_is_current_only_with_the_preview_seam() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(SHELL_FILE), "ShellRoot {}").unwrap();
        assert!(matches!(
            classify_qml_tree(dir.path().to_path_buf()),
            QmlTree::Outdated(_)
        ));
        let shipped = include_str!("../../quickshell/shell.qml");
        assert!(shipped.contains(PREVIEW_QML_MARKER));
        std::fs::write(dir.path().join(SHELL_FILE), shipped).unwrap();
        assert!(matches!(
            classify_qml_tree(dir.path().to_path_buf()),
            QmlTree::Current(_)
        ));
    }

    #[test]
    fn json_shape_is_stable() {
        let report = probe(&env_with(ALL, LayerShell::Present), OsdFrontend::Gtk4);
        let json = serde_json::to_value(&report).unwrap();
        for key in [
            "available",
            "reason",
            "remedy",
            "preferred_frontend",
            "preview_frontend",
            "session",
            "frontends",
        ] {
            assert!(json.get(key).is_some(), "{key}");
        }
        let qs = json["frontends"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["name"] == "quickshell")
            .unwrap();
        assert_eq!(qs["quickshell_available"], true);
        let gtk = json["frontends"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["name"] == "gtk4")
            .unwrap();
        assert!(gtk.get("quickshell_available").is_none());
    }

    #[test]
    fn text_output_lists_reason_and_fix() {
        let text = format_text(&probe(
            &env_with(&[], LayerShell::Absent),
            OsdFrontend::Gtk4,
        ));
        assert!(text.contains("not available"));
        assert!(text.contains("Fix:"));
    }

    /// A fake compositor that answers the registry request with `globals`
    /// and then `wl_callback.done`, split across two writes.
    fn fake_compositor(globals: &'static [&'static str]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("wayland-test");
        let listener = UnixListener::bind(&socket).unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 24];
            stream.read_exact(&mut request).unwrap();
            let mut reply = Vec::new();
            for (i, name) in globals.iter().enumerate() {
                let mut text = name.as_bytes().to_vec();
                text.push(0);
                let len = text.len() as u32;
                while text.len() % 4 != 0 {
                    text.push(0);
                }
                let size = 8 + 4 + 4 + text.len() + 4;
                reply.extend_from_slice(&REGISTRY_ID.to_ne_bytes());
                reply.extend_from_slice(&((size as u32) << 16).to_ne_bytes());
                reply.extend_from_slice(&(i as u32 + 1).to_ne_bytes());
                reply.extend_from_slice(&len.to_ne_bytes());
                reply.extend_from_slice(&text);
                reply.extend_from_slice(&1u32.to_ne_bytes());
            }
            reply.extend_from_slice(&CALLBACK_ID.to_ne_bytes());
            reply.extend_from_slice(&(12u32 << 16).to_ne_bytes());
            reply.extend_from_slice(&0u32.to_ne_bytes());
            let mid = reply.len() / 2;
            stream.write_all(&reply[..mid]).unwrap();
            std::thread::sleep(Duration::from_millis(20));
            stream.write_all(&reply[mid..]).unwrap();
        });
        (dir, socket)
    }

    #[test]
    fn registry_with_layer_shell_is_present() {
        let (_dir, socket) = fake_compositor(&["wl_compositor", LAYER_SHELL_INTERFACE]);
        assert_eq!(probe_layer_shell_at(&socket), LayerShell::Present);
    }

    #[test]
    fn registry_without_layer_shell_is_absent() {
        let (_dir, socket) = fake_compositor(&["wl_compositor", "xdg_wm_base"]);
        assert_eq!(probe_layer_shell_at(&socket), LayerShell::Absent);
    }

    #[test]
    fn missing_socket_is_no_wayland() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            probe_layer_shell_at(&dir.path().join("wayland-9")),
            LayerShell::NoWayland
        );
    }

    #[test]
    fn hangup_is_unreachable() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("wayland-test");
        let listener = UnixListener::bind(&socket).unwrap();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            drop(stream);
        });
        assert!(matches!(
            probe_layer_shell_at(&socket),
            LayerShell::Unreachable(_)
        ));
    }

    #[test]
    fn qml_tree_candidates_include_relocatable_appimage_prefix() {
        let candidates = qml_tree_candidates_with(
            None,
            Some("/xdg/data"),
            Some(Path::new("/home/u")),
            Some(Path::new("/tmp/.mount_vox/usr/bin/voxtype")),
        );
        assert_eq!(
            candidates,
            vec![
                PathBuf::from("/xdg/data/voxtype/quickshell"),
                PathBuf::from("/home/u/.local/share/voxtype/quickshell"),
                PathBuf::from("/tmp/.mount_vox/usr/share/voxtype/quickshell"),
                PathBuf::from("/usr/share/voxtype/quickshell"),
            ]
        );

        let from_lib = qml_tree_candidates_with(
            Some("/override/shell.qml"),
            None,
            Some(Path::new("/home/u")),
            Some(Path::new("/tmp/.mount_vox/usr/lib/voxtype/voxtype-osd")),
        );
        assert_eq!(
            from_lib,
            vec![
                PathBuf::from("/override"),
                PathBuf::from("/home/u/.local/share/voxtype/quickshell"),
                PathBuf::from("/tmp/.mount_vox/usr/share/voxtype/quickshell"),
                PathBuf::from("/usr/share/voxtype/quickshell"),
            ]
        );

        let usr_exe = qml_tree_candidates_with(
            None,
            None,
            Some(Path::new("/home/u")),
            Some(Path::new("/usr/bin/voxtype")),
        );
        assert_eq!(
            usr_exe,
            vec![
                PathBuf::from("/home/u/.local/share/voxtype/quickshell"),
                PathBuf::from("/usr/share/voxtype/quickshell"),
            ]
        );
    }
}
