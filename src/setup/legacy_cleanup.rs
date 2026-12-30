//! Detection and guided cleanup of stale 1.x multi-binary / shim / systemd artifacts.
//!
//! Voxtype 2.0 ships as a single unified binary without variant symlinks,
//! shell wrapper shims, external GGUF worker binaries, or ONNX provider
//! subdirectories. When upgrading from 1.x, leftover binaries, symlinks,
//! `/usr/bin/voxtype` wrappers, or systemd overrides (`ExecStart=`,
//! `VOXTYPE_GGUF_WORKER`, `ORT_MIGRAPHX_MODEL_CACHE_PATH`, `LD_LIBRARY_PATH`)
//! can silently launch the wrong binary or fail startup.
//!
//! Invariants:
//! - Held companion binaries (`voxtype-osd*`, `voxtype-audio-bridge`,
//!   `voxtype-meetings-gtk4`, `meeting-speaker-host`, `voxtype-configure-launcher`)
//!   and `/usr/share/voxtype/{quickshell,omarchy-plugin,osd,osd-recipes,browser-extension}`
//!   are NEVER flagged or deleted.
//! - Every path inspection uses `std::fs::symlink_metadata` (never follows
//!   symlinks) and NEVER calls `remove_dir_all` on or through a symlink.
//! - Read-only stores (`/nix/store`) and dotfile managers (`stow`, `chezmoi`)
//!   are NEVER mutated; exact manual remediation is reported instead.
//! - Never runs `sudo` silently; root-owned paths emit copy-paste commands,
//!   and only user-writable paths are modified upon explicit confirmation.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::config::Config;

/// Held companion binaries that MUST NEVER be flagged or removed.
pub const COMPANION_BINARIES: &[&str] = &[
    "voxtype-osd",
    "voxtype-osd-quickshell",
    "voxtype-osd-gtk4",
    "voxtype-osd-native",
    "voxtype-audio-bridge",
    "voxtype-meetings-gtk4",
    "meeting-speaker-host",
    "voxtype-configure-launcher",
];

/// Data subdirectories under `/usr/share/voxtype` that MUST NEVER be touched.
pub const PRESERVED_SHARE_DIRS: &[&str] = &[
    "quickshell",
    "omarchy-plugin",
    "osd",
    "osd-recipes",
    "browser-extension",
];

const EXACT_LEGACY_NAMES: &[&str] = &[
    "voxtype-avx2",
    "voxtype-avx512",
    "voxtype-vulkan",
    "voxtype-rocm",
    "voxtype-baseline",
    "voxtype-native",
    "voxtype-cpu",
    "voxtype-wrapper.sh",
];

const LEGACY_PREFIXES: &[&str] = &[
    "voxtype-onnx",
    "voxtype-parakeet",
    "voxtype-gguf-worker",
    "voxtype-cuda",
    "voxtype-rocm-",
    "voxtype-aarch64-",
];

/// Polkit dialog reason registered with `omarchy-shell -q omarchy.polkit expect`
/// right before invoking `pkexec`.
pub const POLKIT_EXPECT_REASON: &str =
    "Voxtype needs administrator permission to remove leftover 1.x shims";

const LEGACY_LIB_ENTRIES: &[&str] = &["cuda-12", "cuda-13", "migraphx", "package-variants"];

const OBSOLETE_ENV_PREFIXES: &[&str] = &[
    "VOXTYPE_GGUF_WORKER=",
    "ORT_MIGRAPHX_MODEL_CACHE_PATH=",
    "LD_LIBRARY_PATH=/usr/lib/voxtype",
];

const NOTIFIED_MARKER_NAME: &str = "legacy-binary-notified";

/// Injected filesystem locations so tests can run against synthetic sysroots
/// without touching the real host.
#[derive(Debug, Clone)]
pub struct SystemPaths {
    pub system_bin_dirs: Vec<PathBuf>,
    pub system_lib_dirs: Vec<PathBuf>,
    pub system_active_bins: Vec<PathBuf>,
    pub system_run_markers: Vec<PathBuf>,
    pub system_systemd_user_dir: Option<PathBuf>,
    pub user_bin_dirs: Vec<PathBuf>,
    pub user_lib_dirs: Vec<PathBuf>,
    pub user_active_bins: Vec<PathBuf>,
    pub user_systemd_user_dir: Option<PathBuf>,
    pub launch_agents_dir: Option<PathBuf>,
    pub state_dir: PathBuf,
    pub home_dir: Option<PathBuf>,
    /// Optional sysroot prefix used in synthetic tests to distinguish
    /// root-owned vs user-owned paths.
    pub sysroot: Option<PathBuf>,
}

impl SystemPaths {
    /// Paths on the live host.
    pub fn live() -> Self {
        let base = directories::BaseDirs::new();
        let home_dir = base.as_ref().map(|d| d.home_dir().to_path_buf());
        let config_dir = base.as_ref().map(|d| d.config_dir().to_path_buf());
        let data_dir = base.as_ref().map(|d| d.data_local_dir().to_path_buf());

        let mut user_bin_dirs = Vec::new();
        let mut user_active_bins = Vec::new();
        if let Some(ref home) = home_dir {
            let local_bin = home.join(".local/bin");
            user_active_bins.push(local_bin.join("voxtype"));
            user_bin_dirs.push(local_bin);
        }

        let mut user_lib_dirs = Vec::new();
        if let Some(ref data) = data_dir {
            user_lib_dirs.push(data.join("voxtype"));
        }
        if let Some(ref home) = home_dir {
            let candidate = home.join(".local/lib/voxtype");
            if !user_lib_dirs.contains(&candidate) {
                user_lib_dirs.push(candidate);
            }
        }

        let user_systemd_user_dir = config_dir.map(|c| c.join("systemd/user"));
        let launch_agents_dir = if cfg!(target_os = "macos") {
            home_dir.as_ref().map(|h| h.join("Library/LaunchAgents"))
        } else {
            None
        };

        Self {
            system_bin_dirs: vec![PathBuf::from("/usr/bin"), PathBuf::from("/usr/local/bin")],
            system_lib_dirs: vec![
                PathBuf::from("/usr/lib/voxtype"),
                PathBuf::from("/usr/lib64/voxtype"),
                PathBuf::from("/usr/local/lib/voxtype"),
            ],
            system_active_bins: vec![
                PathBuf::from("/usr/bin/voxtype"),
                PathBuf::from("/usr/local/bin/voxtype"),
            ],
            system_run_markers: vec![PathBuf::from("/run/voxtype-backend-upgrade")],
            system_systemd_user_dir: Some(PathBuf::from("/etc/systemd/user")),
            user_bin_dirs,
            user_lib_dirs,
            user_active_bins,
            user_systemd_user_dir,
            launch_agents_dir,
            state_dir: Config::state_dir(),
            home_dir,
            sysroot: None,
        }
    }

    /// Construct paths rooted under a synthetic sysroot directory (for tests).
    pub fn under_sysroot(root: &Path, home_subdir: &Path) -> Self {
        let home = root.join(home_subdir.strip_prefix("/").unwrap_or(home_subdir));
        Self {
            system_bin_dirs: vec![root.join("usr/bin"), root.join("usr/local/bin")],
            system_lib_dirs: vec![
                root.join("usr/lib/voxtype"),
                root.join("usr/lib64/voxtype"),
                root.join("usr/local/lib/voxtype"),
            ],
            system_active_bins: vec![
                root.join("usr/bin/voxtype"),
                root.join("usr/local/bin/voxtype"),
            ],
            system_run_markers: vec![root.join("run/voxtype-backend-upgrade")],
            system_systemd_user_dir: Some(root.join("etc/systemd/user")),
            user_bin_dirs: vec![home.join(".local/bin")],
            user_lib_dirs: vec![home.join(".local/lib/voxtype")],
            user_active_bins: vec![home.join(".local/bin/voxtype")],
            user_systemd_user_dir: Some(home.join(".config/systemd/user")),
            launch_agents_dir: None,
            state_dir: home.join(".local/state/voxtype"),
            home_dir: Some(home),
            sysroot: Some(root.to_path_buf()),
        }
    }

    /// Format a path for display/remediation commands (stripping synthetic
    /// sysroot prefix if present).
    fn display_path(&self, path: &Path) -> String {
        if let Some(ref root) = self.sysroot {
            if let Ok(rel) = path.strip_prefix(root) {
                return format!("/{}", rel.display());
            }
        }
        path.display().to_string()
    }

    /// Resolve an absolute path referenced inside a unit file, mapping `/...`
    /// into `sysroot` during synthetic tests (without double-prefixing paths
    /// that already begin with `sysroot`).
    fn resolve_unit_exec_path(&self, raw: &str) -> PathBuf {
        let p = Path::new(raw);
        if let Some(ref root) = self.sysroot {
            if p.starts_with(root) {
                return p.to_path_buf();
            }
            if let Ok(rel) = p.strip_prefix("/") {
                return root.join(rel);
            }
        }
        p.to_path_buf()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    LegacyBinary,
    LegacyDirectory,
    LegacyMarker,
    WrapperShim,
    DanglingSymlink,
    LegacySymlink,
    SystemdUnit,
    SystemdDropIn,
    LaunchAgent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyArtifact {
    pub kind: ArtifactKind,
    pub path: PathBuf,
    pub detail: String,
    pub writable_by_user: bool,
    pub safe_auto_fix: bool,
    pub remediation_command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owned_by_package: Option<String>,
}

impl LegacyArtifact {
    /// True when this artifact can be removed or repaired directly as the
    /// current user without administrator elevation.
    pub fn is_user_auto_fixable(&self) -> bool {
        self.writable_by_user && self.safe_auto_fix && self.owned_by_package.is_none()
    }

    /// True when this artifact is root-owned, not owned by an installed distro
    /// package, and safe to remove in a single elevated `pkexec rm -f` call.
    pub fn is_elevated_auto_fixable(&self) -> bool {
        !self.writable_by_user && self.safe_auto_fix && self.owned_by_package.is_none()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyReport {
    pub artifacts: Vec<LegacyArtifact>,
}

impl LegacyReport {
    pub fn is_empty(&self) -> bool {
        self.artifacts.is_empty()
    }

    /// True if an active `voxtype` binary shim/symlink or systemd unit/drop-in
    /// references a stale 1.x path or obsolete worker environment variable.
    pub fn has_active_unit_or_shim(&self) -> bool {
        self.artifacts.iter().any(|a| {
            matches!(
                a.kind,
                ArtifactKind::WrapperShim
                    | ArtifactKind::DanglingSymlink
                    | ArtifactKind::LegacySymlink
                    | ArtifactKind::SystemdUnit
                    | ArtifactKind::SystemdDropIn
                    | ArtifactKind::LaunchAgent
            )
        })
    }

    pub fn user_fixable_count(&self) -> usize {
        self.artifacts
            .iter()
            .filter(|a| a.is_user_auto_fixable())
            .count()
    }

    pub fn elevated_fixable_count(&self) -> usize {
        self.artifacts
            .iter()
            .filter(|a| a.is_elevated_auto_fixable())
            .count()
    }

    pub fn any_fixable_count(&self) -> usize {
        self.user_fixable_count() + self.elevated_fixable_count()
    }

    pub fn manual_remediations(&self) -> Vec<String> {
        let mut seen = BTreeSet::new();
        for a in &self.artifacts {
            if !a.is_user_auto_fixable() {
                seen.insert(a.remediation_command.clone());
            }
        }
        seen.into_iter().collect()
    }

    pub fn fingerprint(&self) -> String {
        let mut keys: Vec<String> = self
            .artifacts
            .iter()
            .map(|a| format!("{:?}:{}", a.kind, a.path.display()))
            .collect();
        keys.sort();
        keys.dedup();
        keys.join("|")
    }
}

/// Distro package manager used to query file ownership.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageManager {
    Pacman,
    Dpkg,
    Rpm,
}

/// Owning distro package reported for a root-owned path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageOwner {
    /// Human-readable package label, e.g. `"voxtype-bin-rc 1.4.2.rc3-1"`.
    pub display: String,
    /// Bare package name suitable for package manager commands, e.g. `"voxtype-bin-rc"`.
    pub package_name: String,
    pub manager: PackageManager,
}

/// Injectable probe for distro package ownership so tests stay deterministic
/// without shelling out to real package managers.
pub trait PackageOwnerProbe {
    fn owner_of(&self, path: &Path) -> Option<PackageOwner>;
}

/// Probe that always reports paths as unowned (used in synthetic sysroot tests).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopPackageOwnerProbe;

impl PackageOwnerProbe for NoopPackageOwnerProbe {
    fn owner_of(&self, _path: &Path) -> Option<PackageOwner> {
        None
    }
}

/// Live host probe using `pacman -Qo`, `dpkg -S`, or `rpm -qf`.
#[derive(Debug, Clone)]
pub struct SystemPackageOwnerProbe {
    manager: Option<(PackageManager, PathBuf)>,
}

impl SystemPackageOwnerProbe {
    pub fn detect() -> Self {
        Self {
            manager: detect_package_manager(),
        }
    }
}

fn detect_package_manager() -> Option<(PackageManager, PathBuf)> {
    let candidates = [
        (PackageManager::Pacman, "pacman", &["/var/lib/pacman"][..]),
        (PackageManager::Dpkg, "dpkg", &["/var/lib/dpkg/status"][..]),
        (
            PackageManager::Rpm,
            "rpm",
            &["/var/lib/rpm", "/usr/lib/sysimage/rpm"][..],
        ),
    ];
    for (mgr, bin, db_paths) in candidates {
        if db_paths.iter().any(|p| Path::new(p).exists()) {
            if let Ok(exe) = which::which(bin) {
                return Some((mgr, exe));
            }
        }
    }
    for (mgr, bin, _) in candidates {
        if let Ok(exe) = which::which(bin) {
            return Some((mgr, exe));
        }
    }
    None
}

/// Parse `LC_ALL=C pacman -Qo <path>` output.
///
/// Example: `"/usr/lib/voxtype/voxtype-avx512 is owned by voxtype-bin-rc 1.4.2.rc3-1"`.
pub fn parse_pacman_owner(stdout: &str) -> Option<PackageOwner> {
    let line = stdout.lines().find(|l| !l.trim().is_empty())?.trim();
    let (_, rhs) = line.split_once(" is owned by ")?;
    let display = rhs.trim();
    let package_name = display.split_whitespace().next()?;
    if package_name.is_empty() {
        return None;
    }
    Some(PackageOwner {
        display: display.to_string(),
        package_name: package_name.to_string(),
        manager: PackageManager::Pacman,
    })
}

/// Parse `LC_ALL=C dpkg -S <path>` output.
///
/// Examples: `"voxtype: /usr/lib/voxtype/voxtype-avx2"` or
/// `"voxtype:amd64: /usr/lib/voxtype/voxtype-avx2"`.
pub fn parse_dpkg_owner(stdout: &str) -> Option<PackageOwner> {
    for raw in stdout.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("diversion ") || line.starts_with("local diversion ")
        {
            continue;
        }
        let Some((lhs, _)) = line.split_once(": ") else {
            continue;
        };
        let first_pkg = lhs.split(',').next()?.trim();
        if first_pkg.is_empty() {
            continue;
        }
        let package_name = first_pkg.split(':').next()?.trim();
        if package_name.is_empty() {
            continue;
        }
        return Some(PackageOwner {
            display: first_pkg.to_string(),
            package_name: package_name.to_string(),
            manager: PackageManager::Dpkg,
        });
    }
    None
}

/// Parse `LC_ALL=C rpm -qf --qf '%{NAME}\t%{NAME}-%{VERSION}-%{RELEASE}\n' <path>` output.
pub fn parse_rpm_owner(stdout: &str) -> Option<PackageOwner> {
    let line = stdout.lines().find(|l| !l.trim().is_empty())?.trim();
    if line.is_empty() || line.contains("is not owned by any package") {
        return None;
    }
    if let Some((name, full)) = line.split_once('\t') {
        let name = name.trim();
        let full = full.trim();
        if !name.is_empty() && !full.is_empty() {
            return Some(PackageOwner {
                display: full.to_string(),
                package_name: name.to_string(),
                manager: PackageManager::Rpm,
            });
        }
    }
    let package_name = line.split_whitespace().next()?;
    Some(PackageOwner {
        display: line.to_string(),
        package_name: package_name.to_string(),
        manager: PackageManager::Rpm,
    })
}

impl PackageOwnerProbe for SystemPackageOwnerProbe {
    fn owner_of(&self, path: &Path) -> Option<PackageOwner> {
        let (manager, exe) = self.manager.as_ref()?;
        let mut cmd = Command::new(exe);
        cmd.env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        match manager {
            PackageManager::Pacman => {
                cmd.arg("-Qo").arg(path);
            }
            PackageManager::Dpkg => {
                cmd.arg("-S").arg(path);
            }
            PackageManager::Rpm => {
                cmd.args(["-qf", "--qf", "%{NAME}\t%{NAME}-%{VERSION}-%{RELEASE}\n"])
                    .arg(path);
            }
        }
        let output = cmd.output().ok()?;
        if !output.status.success() {
            return None;
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        match manager {
            PackageManager::Pacman => parse_pacman_owner(&stdout),
            PackageManager::Dpkg => parse_dpkg_owner(&stdout),
            PackageManager::Rpm => parse_rpm_owner(&stdout),
        }
    }
}

fn package_owner_remediation(owner: &PackageOwner) -> String {
    let remove_cmd = match owner.manager {
        PackageManager::Pacman => format!("sudo pacman -R {}", owner.package_name),
        PackageManager::Dpkg => format!("sudo apt remove {}", owner.package_name),
        PackageManager::Rpm => format!("sudo dnf remove {}", owner.package_name),
    };
    format!(
        "Owned by package {}: upgrade to voxtype 2.0 or remove with `{remove_cmd}`",
        owner.display
    )
}

/// Outcome of an elevated removal invocation (`pkexec rm -f -- <paths...>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ElevatedRemovalResult {
    /// Elevated removal succeeded; all requested paths were removed.
    Removed,
    /// `pkexec` was not found on the system.
    Unavailable(String),
    /// User cancelled authorization or `pkexec` exited with an error.
    Failed(String),
}

/// Injectable elevated remover so elevated cleanup logic can be tested without
/// invoking real `pkexec`.
pub trait ElevatedRemover {
    fn remove_paths(&self, verified_paths: &[PathBuf]) -> ElevatedRemovalResult;
}

/// Build the argv passed after `pkexec` (and joined by single spaces for
/// `omarchy-shell -q omarchy.polkit expect`) from pre-verified paths.
pub fn build_elevated_rm_argv(verified_paths: &[PathBuf]) -> Vec<String> {
    let mut argv = Vec::with_capacity(verified_paths.len() + 3);
    argv.push("rm".to_string());
    argv.push("-f".to_string());
    argv.push("--".to_string());
    for p in verified_paths {
        argv.push(p.to_string_lossy().into_owned());
    }
    argv
}

fn find_omarchy_shell() -> Option<PathBuf> {
    which::which("omarchy-shell").ok().or_else(|| {
        let fallback = PathBuf::from("/usr/share/omarchy/bin/omarchy-shell");
        fallback.is_file().then_some(fallback)
    })
}

/// Live elevated remover using `pkexec` (with `omarchy.polkit expect` on Omarchy).
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemPkexecRemover;

impl ElevatedRemover for SystemPkexecRemover {
    fn remove_paths(&self, verified_paths: &[PathBuf]) -> ElevatedRemovalResult {
        if verified_paths.is_empty() {
            return ElevatedRemovalResult::Removed;
        }
        if running_as_root() {
            for path in verified_paths {
                if let Err(e) = std::fs::remove_file(path) {
                    if e.kind() != std::io::ErrorKind::NotFound {
                        return ElevatedRemovalResult::Failed(format!(
                            "Failed to remove {}: {e}",
                            path.display()
                        ));
                    }
                }
            }
            return ElevatedRemovalResult::Removed;
        }

        let pkexec = which::which("pkexec").ok().or_else(|| {
            let fallback = PathBuf::from("/usr/bin/pkexec");
            fallback.is_file().then_some(fallback)
        });
        let Some(pkexec) = pkexec else {
            return ElevatedRemovalResult::Unavailable(
                "Administrator cleanup unavailable: `pkexec` was not found. Run the sudo commands manually."
                    .to_string(),
            );
        };

        let argv = build_elevated_rm_argv(verified_paths);

        // On Omarchy, register the human-readable reason right before pkexec so
        // the native polkit dialog explains why Voxtype is asking.
        if let Some(shell) = find_omarchy_shell() {
            let expected_cmd = argv.join(" ");
            let _ = Command::new(shell)
                .args([
                    "-q",
                    "omarchy.polkit",
                    "expect",
                    &expected_cmd,
                    POLKIT_EXPECT_REASON,
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }

        let output = match Command::new(pkexec)
            .args(&argv)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
        {
            Ok(out) => out,
            Err(e) => {
                return ElevatedRemovalResult::Failed(format!("Failed to launch pkexec: {e}"));
            }
        };

        if output.status.success() {
            return ElevatedRemovalResult::Removed;
        }

        match output.status.code() {
            Some(126) => ElevatedRemovalResult::Failed(
                "Administrator permission request was cancelled; root-owned 1.x shims were left untouched."
                    .to_string(),
            ),
            Some(127) => ElevatedRemovalResult::Failed(
                "Administrator authorization failed or pkexec could not run; root-owned 1.x shims were left untouched."
                    .to_string(),
            ),
            other => {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                if stderr.is_empty() {
                    ElevatedRemovalResult::Failed(format!(
                        "pkexec exited with status {other:?}; root-owned 1.x shims were left untouched."
                    ))
                } else {
                    ElevatedRemovalResult::Failed(format!("pkexec failed: {stderr}"))
                }
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanupOutcome {
    pub removed_paths: Vec<PathBuf>,
    pub updated_paths: Vec<PathBuf>,
    pub skipped_manual: Vec<LegacyArtifact>,
    pub errors: Vec<String>,
    pub systemd_reload_needed: bool,
}

/// True if `name` is one of the held companion binaries or helper scripts that
/// must never be flagged or deleted.
pub fn is_companion_binary(name: &str) -> bool {
    COMPANION_BINARIES.contains(&name)
}

/// True if `name` matches a retired 1.x variant, worker, or wrapper binary.
pub fn is_legacy_binary_name(name: &str) -> bool {
    if is_companion_binary(name) || name == "voxtype" {
        return false;
    }
    if EXACT_LEGACY_NAMES.contains(&name) {
        return true;
    }
    if LEGACY_PREFIXES.iter().any(|p| name.starts_with(p)) {
        return true;
    }
    // Release tarballs / standalone binaries such as voxtype-1.2.0-linux-x86_64-avx2
    name.starts_with("voxtype-") && name.contains("-linux-")
}

/// True when `target` lives in a read-only store or dotfile manager tree.
fn is_managed_external_target(target: &Path) -> ManagedBy {
    let s = target.to_string_lossy();
    if target.starts_with("/nix/store") || s.contains("/nix/store/") {
        return ManagedBy::Nix;
    }
    if s.contains("/stow/")
        || s.contains("/chezmoi/")
        || s.contains("/.local/share/chezmoi")
        || s.contains("/.dotfiles/")
        || s.contains("/dotfiles/")
    {
        return ManagedBy::Dotfiles;
    }
    ManagedBy::None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ManagedBy {
    None,
    Nix,
    Dotfiles,
}

fn path_writable_by_user(path: &Path, is_system_scope: bool) -> bool {
    if is_system_scope && !running_as_root() {
        return false;
    }
    if is_managed_external_target(path) != ManagedBy::None {
        return false;
    }
    #[cfg(unix)]
    {
        let check_target = match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_symlink() => path.parent().unwrap_or(path),
            Ok(_) => path,
            Err(_) => path.parent().unwrap_or(path),
        };
        if let Ok(c_path) = std::ffi::CString::new(check_target.as_os_str().as_encoded_bytes()) {
            // SAFETY: c_path is NUL-terminated and W_OK is a valid mode flag.
            let ok = unsafe { libc::access(c_path.as_ptr(), libc::W_OK) == 0 };
            if !ok {
                return false;
            }
        }
        if let Some(parent) = path.parent() {
            if let Ok(c_parent) = std::ffi::CString::new(parent.as_os_str().as_encoded_bytes()) {
                let parent_ok = unsafe { libc::access(c_parent.as_ptr(), libc::W_OK) == 0 };
                if !parent_ok {
                    return false;
                }
            }
        }
    }
    true
}

fn running_as_root() -> bool {
    #[cfg(unix)]
    {
        // SAFETY: geteuid() is always safe to call.
        unsafe { libc::geteuid() == 0 }
    }
    #[cfg(not(unix))]
    {
        false
    }
}

fn external_target_remediation(managed: ManagedBy, display_path: &str, target: &Path) -> String {
    match managed {
        ManagedBy::Nix => format!(
            "Managed by Nix/Home Manager ({display_path} -> {}); update your flake/Home Manager config to voxtype 2.0 instead of editing directly",
            target.display()
        ),
        ManagedBy::Dotfiles => format!(
            "Managed by dotfiles/stow/chezmoi ({display_path} -> {}); update your dotfiles repository instead of deleting directly",
            target.display()
        ),
        ManagedBy::None => format!("Remove or update {display_path}"),
    }
}

struct EntryClassification {
    writable_by_user: bool,
    safe_auto_fix: bool,
    owned_by_package: Option<String>,
    detail_suffix: Option<String>,
    override_remediation: Option<String>,
}

fn probe_path<'a>(paths: &SystemPaths, path: &'a Path) -> Cow<'a, Path> {
    if let Some(ref root) = paths.sysroot {
        if let Ok(rel) = path.strip_prefix(root) {
            return Cow::Owned(PathBuf::from("/").join(rel));
        }
    }
    Cow::Borrowed(path)
}

/// Compute a canonical deduplication key for a directory entry without
/// following the entry itself if it is a symlink.
///
/// On Arch/Omarchy and Fedora, `/usr/lib64` is a symlink to `/usr/lib`.
/// Canonicalizing the parent directory resolves `/usr/lib64/voxtype/foo` to
/// `/usr/lib/voxtype/foo` while keeping symlinks distinct from their targets.
fn canonical_entry_key(path: &Path) -> PathBuf {
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        if let Ok(canon_parent) = std::fs::canonicalize(parent) {
            return canon_parent.join(name);
        }
    }
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn is_lib64_alias(path: &Path) -> bool {
    path.components()
        .any(|c| c.as_os_str() == std::ffi::OsStr::new("lib64"))
}

#[derive(Default)]
struct SeenPaths {
    dirs: BTreeSet<PathBuf>,
    #[cfg(unix)]
    dir_inodes: BTreeSet<(u64, u64)>,
    entries: BTreeSet<PathBuf>,
}

impl SeenPaths {
    fn mark_dir(&mut self, dir: &Path, meta: &std::fs::Metadata) -> bool {
        let canon = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        let inserted_path = self.dirs.insert(canon);
        #[cfg(unix)]
        let inserted_inode = {
            use std::os::unix::fs::MetadataExt;
            self.dir_inodes.insert((meta.dev(), meta.ino()))
        };
        #[cfg(not(unix))]
        let inserted_inode = true;
        inserted_path && inserted_inode
    }

    fn mark_entry(&mut self, path: &Path) -> bool {
        self.entries.insert(canonical_entry_key(path))
    }
}

/// True when a symlink target inside `/usr/lib/voxtype` (or `/usr/lib64/voxtype`,
/// `/usr/local/lib/voxtype`) points directly to the unified 2.0 binary
/// (`.../voxtype`), as installed by Arch/Omarchy packages so 1.x -> 2.0 pacman
/// upgrades avoid file-conflict errors on untracked `/usr/bin/voxtype`.
fn is_unified_lib_binary_target(target: &Path) -> bool {
    let Some(name) = target.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if name != "voxtype" {
        return false;
    }
    matches!(
        target.parent().and_then(|p| p.to_str()),
        Some("/usr/lib/voxtype" | "/usr/lib64/voxtype" | "/usr/local/lib/voxtype")
    )
}

fn is_legacy_lib_target(target: &Path) -> bool {
    target.to_string_lossy().contains("/usr/lib/voxtype/") && !is_unified_lib_binary_target(target)
}

fn is_working_voxtype_binary(paths: &SystemPaths, candidate: &Path) -> bool {
    let Ok(sym_meta) = std::fs::symlink_metadata(candidate) else {
        return false;
    };
    if sym_meta.file_type().is_symlink() {
        let Ok(raw_target) = std::fs::read_link(candidate) else {
            return false;
        };
        let target_name = raw_target
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if is_legacy_binary_name(target_name) || is_legacy_lib_target(&raw_target) {
            return false;
        }
        let resolved = if raw_target.is_absolute() {
            paths.resolve_unit_exec_path(&raw_target.to_string_lossy())
        } else {
            candidate
                .parent()
                .map(|p| p.join(&raw_target))
                .unwrap_or_else(|| raw_target.clone())
        };
        let Ok(target_meta) = std::fs::metadata(&resolved) else {
            return false;
        };
        if !target_meta.is_file() {
            return false;
        }
        return !read_prefix_utf8(&resolved, 4096).is_some_and(|t| is_legacy_wrapper_text(&t));
    }
    if !sym_meta.is_file() {
        return false;
    }
    !read_prefix_utf8(candidate, 4096).is_some_and(|t| is_legacy_wrapper_text(&t))
}

fn has_other_working_voxtype(paths: &SystemPaths, exclude: &Path) -> bool {
    let exclude_key = canonical_entry_key(exclude);
    let mut candidates: Vec<PathBuf> = Vec::new();
    candidates.extend(paths.user_active_bins.iter().cloned());
    candidates.extend(paths.system_active_bins.iter().cloned());
    if paths.sysroot.is_none() {
        if let Ok(exe) = std::env::current_exe() {
            candidates.push(exe);
        }
    }
    candidates.into_iter().any(|cand| {
        canonical_entry_key(&cand) != exclude_key && is_working_voxtype_binary(paths, &cand)
    })
}

fn classify_entry_permissions(
    paths: &SystemPaths,
    path: &Path,
    is_system_scope: bool,
    meta: &std::fs::Metadata,
    allow_elevated_auto_fix: bool,
    probe: &dyn PackageOwnerProbe,
) -> EntryClassification {
    let display = paths.display_path(path);
    if meta.file_type().is_symlink() {
        if let Ok(target) = std::fs::read_link(path) {
            let managed = is_managed_external_target(&target);
            if managed != ManagedBy::None {
                return EntryClassification {
                    writable_by_user: false,
                    safe_auto_fix: false,
                    owned_by_package: None,
                    detail_suffix: None,
                    override_remediation: Some(external_target_remediation(
                        managed, &display, &target,
                    )),
                };
            }
        }
    }
    if is_system_scope {
        let query_path = probe_path(paths, path);
        if let Some(owner) = probe.owner_of(&query_path) {
            let remediation = package_owner_remediation(&owner);
            let suffix = format!(" (owned by package {})", owner.display);
            return EntryClassification {
                writable_by_user: false,
                safe_auto_fix: false,
                owned_by_package: Some(owner.display),
                detail_suffix: Some(suffix),
                override_remediation: Some(remediation),
            };
        }
        return EntryClassification {
            writable_by_user: false,
            safe_auto_fix: allow_elevated_auto_fix,
            owned_by_package: None,
            detail_suffix: None,
            override_remediation: None,
        };
    }
    let writable = path_writable_by_user(path, false);
    EntryClassification {
        writable_by_user: writable,
        safe_auto_fix: writable,
        owned_by_package: None,
        detail_suffix: None,
        override_remediation: None,
    }
}

fn inspect_dir_entries(
    paths: &SystemPaths,
    dir: &Path,
    is_lib_dir: bool,
    is_system_scope: bool,
    seen: &mut SeenPaths,
    probe: &dyn PackageOwnerProbe,
    out: &mut Vec<LegacyArtifact>,
) {
    let Ok(dir_meta) = std::fs::symlink_metadata(dir) else {
        return;
    };
    if dir_meta.file_type().is_symlink() {
        // Never traverse into a symlinked lib/bin directory or delete its target's contents.
        if let Ok(raw_target) = std::fs::read_link(dir) {
            let target_str = raw_target.to_string_lossy();
            let target_name = raw_target
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            let legacy_target =
                target_str.contains("/usr/lib/voxtype") || is_legacy_binary_name(target_name);
            if legacy_target && seen.mark_entry(dir) {
                let display = paths.display_path(dir);
                let owner = if is_system_scope {
                    probe.owner_of(&probe_path(paths, dir))
                } else {
                    None
                };
                let mut detail = format!(
                    "Symlinked directory at {display} points to legacy 1.x target {} (target protected; not traversed)",
                    raw_target.display()
                );
                let (owned_by_package, remediation_command) = if let Some(owner) = owner {
                    detail.push_str(&format!(" (owned by package {})", owner.display));
                    let rem = package_owner_remediation(&owner);
                    (Some(owner.display), rem)
                } else if is_system_scope {
                    (None, format!("sudo rm {display}"))
                } else {
                    (None, format!("rm {display}"))
                };
                out.push(LegacyArtifact {
                    kind: ArtifactKind::LegacySymlink,
                    path: dir.to_path_buf(),
                    detail,
                    writable_by_user: false,
                    safe_auto_fix: false,
                    remediation_command,
                    owned_by_package,
                });
            }
        }
        return;
    }
    if !dir_meta.is_dir() {
        return;
    }
    if !seen.mark_dir(dir, &dir_meta) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut sorted: Vec<_> = entries.flatten().collect();
    sorted.sort_by_key(|e| e.file_name());

    for entry in sorted {
        let path = entry.path();
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if is_companion_binary(&name) {
            continue;
        }
        let is_legacy_lib_subdir = is_lib_dir && LEGACY_LIB_ENTRIES.contains(&name.as_str());
        let is_legacy_bin = is_legacy_binary_name(&name);
        if !is_legacy_lib_subdir && !is_legacy_bin {
            continue;
        }
        if !seen.mark_entry(&path) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };

        let kind = if meta.file_type().is_symlink() {
            ArtifactKind::LegacySymlink
        } else if meta.is_dir() {
            ArtifactKind::LegacyDirectory
        } else if name == "package-variants" {
            ArtifactKind::LegacyMarker
        } else {
            ArtifactKind::LegacyBinary
        };

        let mut detail = match kind {
            ArtifactKind::LegacyDirectory => {
                format!(
                    "Stale 1.x provider directory: {}",
                    paths.display_path(&path)
                )
            }
            ArtifactKind::LegacyMarker => {
                format!("Stale 1.x variant marker: {}", paths.display_path(&path))
            }
            ArtifactKind::LegacySymlink => {
                format!("Stale 1.x symlink: {}", paths.display_path(&path))
            }
            _ => format!("Stale 1.x binary/script: {}", paths.display_path(&path)),
        };

        // Elevated cleanup uses `pkexec rm -f -- <files...>` (never recursive `rm -rf`).
        let allow_elevated = kind != ArtifactKind::LegacyDirectory;
        let class =
            classify_entry_permissions(paths, &path, is_system_scope, &meta, allow_elevated, probe);
        if let Some(suffix) = class.detail_suffix {
            detail.push_str(&suffix);
        }
        let display = paths.display_path(&path);
        let remediation_command = class.override_remediation.unwrap_or_else(|| {
            if is_system_scope {
                if kind == ArtifactKind::LegacyDirectory {
                    format!("sudo rm -rf {display}")
                } else {
                    format!("sudo rm -f {display}")
                }
            } else if kind == ArtifactKind::LegacyDirectory {
                format!("rm -rf {display}")
            } else {
                format!("rm -f {display}")
            }
        });

        out.push(LegacyArtifact {
            kind,
            path,
            detail,
            writable_by_user: class.writable_by_user,
            safe_auto_fix: class.safe_auto_fix,
            remediation_command,
            owned_by_package: class.owned_by_package,
        });
    }
}

fn read_prefix_utf8(path: &Path, limit: usize) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut buf = vec![0u8; limit];
    let n = f.read(&mut buf).ok()?;
    buf.truncate(n);
    // Reject ELF or binary files quickly before converting to lossy UTF-8.
    if buf.starts_with(b"\x7fELF") || buf.contains(&0) {
        return None;
    }
    String::from_utf8(buf).ok()
}

fn is_legacy_wrapper_text(text: &str) -> bool {
    text.contains("exec /usr/lib/voxtype/")
        || text.contains("ORT_MIGRAPHX_MODEL_CACHE_PATH")
        || text.contains("voxtype-wrapper.sh")
}

fn inspect_active_bin(
    paths: &SystemPaths,
    bin_path: &Path,
    is_system_scope: bool,
    seen: &mut SeenPaths,
    probe: &dyn PackageOwnerProbe,
    out: &mut Vec<LegacyArtifact>,
) {
    if !seen.mark_entry(bin_path) {
        return;
    }
    let Ok(meta) = std::fs::symlink_metadata(bin_path) else {
        return;
    };
    let display = paths.display_path(bin_path);

    if meta.file_type().is_symlink() {
        let Ok(raw_target) = std::fs::read_link(bin_path) else {
            return;
        };
        let resolved_target = if raw_target.is_absolute() {
            paths.resolve_unit_exec_path(&raw_target.to_string_lossy())
        } else {
            bin_path
                .parent()
                .map(|p| p.join(&raw_target))
                .unwrap_or_else(|| raw_target.clone())
        };
        let target_name = raw_target
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        let target_exists = std::fs::symlink_metadata(&resolved_target).is_ok();

        // False-positive guard: valid 2.0 single-binary symlinks (e.g.
        // ~/.local/bin/voxtype -> /usr/bin/voxtype, /nix/store/.../bin/voxtype,
        // or Arch/Omarchy /usr/bin/voxtype -> /usr/lib/voxtype/voxtype)
        // are NEVER flagged.
        let points_to_legacy_name =
            is_legacy_binary_name(target_name) || is_legacy_lib_target(&raw_target);
        let points_to_wrapper = target_exists
            && std::fs::symlink_metadata(&resolved_target)
                .map(|m| m.is_file())
                .unwrap_or(false)
            && read_prefix_utf8(&resolved_target, 4096).is_some_and(|t| is_legacy_wrapper_text(&t));

        if !points_to_legacy_name && !points_to_wrapper && target_exists {
            return;
        }

        let kind = if !target_exists {
            ArtifactKind::DanglingSymlink
        } else if points_to_wrapper {
            ArtifactKind::WrapperShim
        } else {
            ArtifactKind::LegacySymlink
        };
        let mut detail = if !target_exists {
            format!("Dangling symlink at {display} -> {}", raw_target.display())
        } else {
            format!(
                "Symlink at {display} points to legacy 1.x target {}",
                raw_target.display()
            )
        };

        // Never delete `/usr/bin/voxtype` via elevated cleanup unless it is
        // already dangling OR another working `voxtype` binary exists.
        let other_working = has_other_working_voxtype(paths, bin_path);
        let allow_elevated = !target_exists || other_working;
        let class = classify_entry_permissions(
            paths,
            bin_path,
            is_system_scope,
            &meta,
            allow_elevated,
            probe,
        );
        if let Some(suffix) = class.detail_suffix {
            detail.push_str(&suffix);
        }
        let remediation_command = class.override_remediation.unwrap_or_else(|| {
            if is_system_scope {
                if other_working {
                    format!("sudo rm -f {display}")
                } else {
                    format!(
                        "sudo rm -f {display} && reinstall the voxtype 2.0 package (or link the 2.0 voxtype binary)"
                    )
                }
            } else {
                format!("rm -f {display}")
            }
        });

        out.push(LegacyArtifact {
            kind,
            path: bin_path.to_path_buf(),
            detail,
            writable_by_user: class.writable_by_user,
            safe_auto_fix: class.safe_auto_fix,
            remediation_command,
            owned_by_package: class.owned_by_package,
        });
        return;
    }

    if meta.is_file() {
        if let Some(text) = read_prefix_utf8(bin_path, 4096) {
            if is_legacy_wrapper_text(&text) {
                let other_working = has_other_working_voxtype(paths, bin_path);
                let class = classify_entry_permissions(
                    paths,
                    bin_path,
                    is_system_scope,
                    &meta,
                    other_working,
                    probe,
                );
                let mut detail = format!("Stale 1.x wrapper script at {display}");
                if let Some(suffix) = class.detail_suffix {
                    detail.push_str(&suffix);
                }
                let remediation_command = class.override_remediation.unwrap_or_else(|| {
                    if is_system_scope {
                        if other_working {
                            format!("sudo rm -f {display}")
                        } else {
                            format!(
                                "sudo rm -f {display} && reinstall the voxtype 2.0 package so {display} is the single 2.0 binary"
                            )
                        }
                    } else {
                        format!("rm -f {display}")
                    }
                });
                out.push(LegacyArtifact {
                    kind: ArtifactKind::WrapperShim,
                    path: bin_path.to_path_buf(),
                    detail,
                    writable_by_user: class.writable_by_user,
                    safe_auto_fix: class.safe_auto_fix,
                    remediation_command,
                    owned_by_package: class.owned_by_package,
                });
            }
        }
    }
}

fn strip_exec_start_rhs(line: &str) -> Option<&str> {
    let rest = line.trim().strip_prefix("ExecStart")?;
    let rest = rest.trim_start();
    let rhs = rest.strip_prefix('=')?.trim();
    Some(rhs)
}

fn is_bare_exec_start_reset(line: &str) -> bool {
    strip_exec_start_rhs(line).is_some_and(str::is_empty)
}

fn extract_exec_start_binary(line: &str) -> Option<&str> {
    let rest = strip_exec_start_rhs(line)?;
    if rest.is_empty() {
        return None;
    }
    // Strip systemd command prefixes (-, @, +, !, !!)
    let rest = rest.trim_start_matches(['-', '@', '+', '!']);
    if let Some(quoted) = rest.strip_prefix('"') {
        quoted.split('"').next().filter(|s| !s.is_empty())
    } else {
        rest.split_whitespace().next()
    }
}

fn is_obsolete_env_line(line: &str) -> bool {
    let trimmed = line.trim();
    let Some(rest) = trimmed.strip_prefix("Environment=") else {
        return false;
    };
    let val = rest.trim().trim_matches('"').trim_matches('\'');
    OBSOLETE_ENV_PREFIXES
        .iter()
        .any(|prefix| val.starts_with(prefix))
}

fn inspect_systemd_file(
    paths: &SystemPaths,
    unit_path: &Path,
    kind: ArtifactKind,
    is_system_scope: bool,
    seen: &mut SeenPaths,
    probe: &dyn PackageOwnerProbe,
    out: &mut Vec<LegacyArtifact>,
) {
    if !seen.mark_entry(unit_path) {
        return;
    }
    let Ok(meta) = std::fs::symlink_metadata(unit_path) else {
        return;
    };
    let Ok(content) = std::fs::read_to_string(unit_path) else {
        return;
    };

    let mut reasons = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if let Some(exec_bin) = extract_exec_start_binary(trimmed) {
            let basename = Path::new(exec_bin)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            let is_legacy_target = is_legacy_binary_name(basename)
                || is_legacy_lib_target(Path::new(exec_bin))
                || exec_bin.contains("voxtype-wrapper.sh");

            let resolved = paths.resolve_unit_exec_path(exec_bin);
            let missing_target =
                Path::new(exec_bin).is_absolute() && std::fs::symlink_metadata(&resolved).is_err();

            if is_legacy_target {
                reasons.push(format!("ExecStart points to 1.x path '{exec_bin}'"));
            } else if missing_target {
                reasons.push(format!("ExecStart points to missing binary '{exec_bin}'"));
            }
        } else if is_obsolete_env_line(trimmed) {
            reasons.push(format!("obsolete 1.x setting: {trimmed}"));
        }
    }

    if reasons.is_empty() {
        return;
    }

    let class = classify_entry_permissions(paths, unit_path, is_system_scope, &meta, false, probe);
    let display = paths.display_path(unit_path);
    let mut detail = format!("{display}: {}", reasons.join("; "));
    if let Some(suffix) = class.detail_suffix {
        detail.push_str(&suffix);
    }
    let remediation_command = class.override_remediation.unwrap_or_else(|| {
        if is_system_scope {
            format!("sudo rm -f {display} && systemctl --user daemon-reload")
        } else if kind == ArtifactKind::SystemdUnit {
            "voxtype setup migrate --cleanup-binaries --yes".to_string()
        } else {
            format!(
                "rm -f {display} && systemctl --user daemon-reload && systemctl --user restart voxtype"
            )
        }
    });

    out.push(LegacyArtifact {
        kind,
        path: unit_path.to_path_buf(),
        detail,
        writable_by_user: class.writable_by_user,
        safe_auto_fix: class.safe_auto_fix,
        remediation_command,
        owned_by_package: class.owned_by_package,
    });
}

fn inspect_systemd_dir(
    paths: &SystemPaths,
    dir: &Path,
    is_system_scope: bool,
    seen: &mut SeenPaths,
    probe: &dyn PackageOwnerProbe,
    out: &mut Vec<LegacyArtifact>,
) {
    inspect_systemd_file(
        paths,
        &dir.join("voxtype.service"),
        ArtifactKind::SystemdUnit,
        is_system_scope,
        seen,
        probe,
        out,
    );
    let dropin_dir = dir.join("voxtype.service.d");
    if std::fs::symlink_metadata(&dropin_dir)
        .is_ok_and(|m| !m.file_type().is_symlink() && m.is_dir())
    {
        if let Ok(entries) = std::fs::read_dir(&dropin_dir) {
            let mut files: Vec<_> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("conf"))
                .collect();
            files.sort();
            for conf in files {
                inspect_systemd_file(
                    paths,
                    &conf,
                    ArtifactKind::SystemdDropIn,
                    is_system_scope,
                    seen,
                    probe,
                    out,
                );
            }
        }
    }
}

fn inspect_launch_agents(
    paths: &SystemPaths,
    dir: &Path,
    probe: &dyn PackageOwnerProbe,
    out: &mut Vec<LegacyArtifact>,
) {
    if !std::fs::symlink_metadata(dir).is_ok_and(|m| !m.file_type().is_symlink() && m.is_dir()) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<_> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.starts_with("com.voxtype") && n.ends_with(".plist"))
        })
        .collect();
    files.sort();
    for plist in files {
        let Ok(meta) = std::fs::symlink_metadata(&plist) else {
            continue;
        };
        let Ok(content) = std::fs::read_to_string(&plist) else {
            continue;
        };
        if content.contains("voxtype-bin") {
            let class = classify_entry_permissions(paths, &plist, false, &meta, false, probe);
            let display = paths.display_path(&plist);
            out.push(LegacyArtifact {
                kind: ArtifactKind::LaunchAgent,
                path: plist,
                detail: format!("{display}: references legacy 'voxtype-bin' wrapper"),
                writable_by_user: class.writable_by_user,
                safe_auto_fix: class.safe_auto_fix,
                remediation_command: class
                    .override_remediation
                    .unwrap_or_else(|| "voxtype setup launchd".to_string()),
                owned_by_package: class.owned_by_package,
            });
        }
    }
}

/// Inspect all known system and user locations for stale 1.x artifacts.
///
/// On a live host (`paths.sysroot.is_none()`), root-owned paths are queried
/// against the host package manager (`pacman`, `dpkg`, or `rpm`) so files owned
/// by an installed 1.x package are never marked auto-fixable. Synthetic sysroot
/// calls default to [`NoopPackageOwnerProbe`] so tests stay deterministic.
pub fn inspect(paths: &SystemPaths) -> LegacyReport {
    if paths.sysroot.is_some() {
        inspect_with_probe(paths, &NoopPackageOwnerProbe)
    } else {
        let probe = SystemPackageOwnerProbe::detect();
        inspect_with_probe(paths, &probe)
    }
}

/// Inspect all known system and user locations with an explicit package-owner
/// probe (for deterministic testing and custom host environments).
pub fn inspect_with_probe(paths: &SystemPaths, probe: &dyn PackageOwnerProbe) -> LegacyReport {
    let mut artifacts = Vec::new();
    let mut seen = SeenPaths::default();

    // Always prefer `/usr/lib` over `/usr/lib64` when the two alias each other
    // (Arch, Omarchy, Fedora) so display paths stay clean and canonical.
    let mut ordered_sys_lib: Vec<&PathBuf> = paths
        .system_lib_dirs
        .iter()
        .filter(|d| !is_lib64_alias(d))
        .collect();
    ordered_sys_lib.extend(paths.system_lib_dirs.iter().filter(|d| is_lib64_alias(d)));

    for dir in ordered_sys_lib {
        inspect_dir_entries(paths, dir, true, true, &mut seen, probe, &mut artifacts);
    }
    for dir in &paths.user_lib_dirs {
        inspect_dir_entries(paths, dir, true, false, &mut seen, probe, &mut artifacts);
    }
    for dir in &paths.system_bin_dirs {
        inspect_dir_entries(paths, dir, false, true, &mut seen, probe, &mut artifacts);
    }
    for dir in &paths.user_bin_dirs {
        inspect_dir_entries(paths, dir, false, false, &mut seen, probe, &mut artifacts);
    }

    for marker in &paths.system_run_markers {
        if !seen.mark_entry(marker) {
            continue;
        }
        if let Ok(meta) = std::fs::symlink_metadata(marker) {
            let allow_elevated = !meta.is_dir() || meta.file_type().is_symlink();
            let class =
                classify_entry_permissions(paths, marker, true, &meta, allow_elevated, probe);
            let display = paths.display_path(marker);
            let mut detail = format!("Stale 1.x upgrade marker: {display}");
            if let Some(suffix) = class.detail_suffix {
                detail.push_str(&suffix);
            }
            artifacts.push(LegacyArtifact {
                kind: ArtifactKind::LegacyMarker,
                path: marker.clone(),
                detail,
                writable_by_user: class.writable_by_user,
                safe_auto_fix: class.safe_auto_fix,
                remediation_command: class
                    .override_remediation
                    .unwrap_or_else(|| format!("sudo rm -f {display}")),
                owned_by_package: class.owned_by_package,
            });
        }
    }

    for active in &paths.system_active_bins {
        inspect_active_bin(paths, active, true, &mut seen, probe, &mut artifacts);
    }
    for active in &paths.user_active_bins {
        inspect_active_bin(paths, active, false, &mut seen, probe, &mut artifacts);
    }

    if let Some(ref dir) = paths.user_systemd_user_dir {
        inspect_systemd_dir(paths, dir, false, &mut seen, probe, &mut artifacts);
    }
    if let Some(ref dir) = paths.system_systemd_user_dir {
        inspect_systemd_dir(paths, dir, true, &mut seen, probe, &mut artifacts);
    }
    if let Some(ref dir) = paths.launch_agents_dir {
        inspect_launch_agents(paths, dir, probe, &mut artifacts);
    }

    LegacyReport { artifacts }
}

fn flush_dropin_section<'a>(
    section: &mut Vec<&'a str>,
    out: &mut Vec<&'a str>,
    has_setting: &mut bool,
    paths: &SystemPaths,
) {
    let mut filtered: Vec<&'a str> = Vec::with_capacity(section.len());
    let mut has_valid_exec_start = false;

    for line in section.drain(..) {
        let trimmed = line.trim();
        let drop_line = if let Some(exec_bin) = extract_exec_start_binary(trimmed) {
            let basename = Path::new(exec_bin)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            let is_legacy = is_legacy_binary_name(basename)
                || is_legacy_lib_target(Path::new(exec_bin))
                || exec_bin.contains("voxtype-wrapper.sh");
            let missing = Path::new(exec_bin).is_absolute()
                && std::fs::symlink_metadata(paths.resolve_unit_exec_path(exec_bin)).is_err();
            is_legacy || missing
        } else {
            is_obsolete_env_line(trimmed)
        };

        if drop_line {
            continue;
        }
        if extract_exec_start_binary(trimmed).is_some() {
            has_valid_exec_start = true;
        }
        filtered.push(line);
    }

    for line in filtered {
        let trimmed = line.trim();
        if !has_valid_exec_start && is_bare_exec_start_reset(trimmed) {
            continue;
        }
        if !trimmed.is_empty()
            && !trimmed.starts_with('#')
            && !trimmed.starts_with(';')
            && !(trimmed.starts_with('[') && trimmed.ends_with(']'))
        {
            *has_setting = true;
        }
        out.push(line);
    }
}

/// Clean up stale systemd drop-in lines, removing the file if nothing meaningful remains.
fn clean_dropin_file(path: &Path, paths: &SystemPaths) -> anyhow::Result<bool> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        anyhow::bail!("refusing to modify symlinked drop-in {}", path.display());
    }
    let content = std::fs::read_to_string(path)?;
    let mut kept_lines: Vec<&str> = Vec::new();
    let mut has_remaining_setting = false;

    // Process per INI section so a bare `ExecStart=` reset line is also
    // dropped whenever no non-legacy `ExecStart=<bin>` remains in that section.
    let mut section_lines: Vec<&str> = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') && !section_lines.is_empty() {
            flush_dropin_section(
                &mut section_lines,
                &mut kept_lines,
                &mut has_remaining_setting,
                paths,
            );
        }
        section_lines.push(line);
    }
    flush_dropin_section(
        &mut section_lines,
        &mut kept_lines,
        &mut has_remaining_setting,
        paths,
    );

    if !has_remaining_setting {
        std::fs::remove_file(path)?;
        Ok(false)
    } else {
        let mut updated = kept_lines.join("\n");
        if !updated.ends_with('\n') {
            updated.push('\n');
        }
        std::fs::write(path, updated)?;
        Ok(true)
    }
}

/// Verify and whitelist the exact root-owned artifact paths eligible for a
/// single elevated `pkexec rm -f -- <paths...>` call.
///
/// Defense-in-depth invariants (enforced even on caller-supplied artifacts):
/// - Must be `!writable_by_user && safe_auto_fix && owned_by_package.is_none()`
/// - Must be an absolute path inside an allowed system location
/// - Must NEVER be a companion binary (`COMPANION_BINARIES`)
/// - Must NEVER be a real directory (only regular files or symlinks)
/// - Must NEVER live in or point into `/nix/store` or a dotfiles tree
/// - An active `voxtype` binary/shim is only eligible if dangling or if another
///   working `voxtype` binary exists.
pub fn verified_elevated_removal_paths(
    paths: &SystemPaths,
    artifacts: &[LegacyArtifact],
) -> Vec<PathBuf> {
    let mut allowed_parents: BTreeSet<PathBuf> = BTreeSet::new();
    for dir in paths
        .system_lib_dirs
        .iter()
        .chain(paths.system_bin_dirs.iter())
    {
        if let Ok(canon) = std::fs::canonicalize(dir) {
            allowed_parents.insert(canon);
        }
        allowed_parents.insert(dir.clone());
    }
    for p in paths
        .system_run_markers
        .iter()
        .chain(paths.system_active_bins.iter())
    {
        if let Some(parent) = p.parent() {
            if let Ok(canon) = std::fs::canonicalize(parent) {
                allowed_parents.insert(canon);
            }
            allowed_parents.insert(parent.to_path_buf());
        }
    }

    let mut verified = Vec::new();
    let mut seen_keys = BTreeSet::new();

    for artifact in artifacts {
        if !artifact.is_elevated_auto_fixable() {
            continue;
        }
        if !matches!(
            artifact.kind,
            ArtifactKind::LegacyBinary
                | ArtifactKind::LegacyMarker
                | ArtifactKind::LegacySymlink
                | ArtifactKind::DanglingSymlink
                | ArtifactKind::WrapperShim
        ) {
            continue;
        }
        if !artifact.path.is_absolute() {
            continue;
        }
        if is_managed_external_target(&artifact.path) != ManagedBy::None {
            continue;
        }
        let Some(name) = artifact.path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if is_companion_binary(name) {
            continue;
        }
        let allowed_name = is_legacy_binary_name(name)
            || name == "package-variants"
            || name == "voxtype-backend-upgrade"
            || name == "voxtype";
        if !allowed_name {
            continue;
        }
        let Some(parent) = artifact.path.parent() else {
            continue;
        };
        let parent_ok = allowed_parents.contains(parent)
            || std::fs::canonicalize(parent)
                .ok()
                .is_some_and(|c| allowed_parents.contains(&c));
        if !parent_ok {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&artifact.path) else {
            continue;
        };
        if meta.is_dir() && !meta.file_type().is_symlink() {
            continue;
        }
        if meta.file_type().is_symlink() {
            if let Ok(target) = std::fs::read_link(&artifact.path) {
                if is_managed_external_target(&target) != ManagedBy::None {
                    continue;
                }
            }
        }
        if name == "voxtype"
            && artifact.kind != ArtifactKind::DanglingSymlink
            && !has_other_working_voxtype(paths, &artifact.path)
        {
            continue;
        }
        if seen_keys.insert(canonical_entry_key(&artifact.path)) {
            verified.push(artifact.path.clone());
        }
    }

    verified
}

/// Remove/repair user-writable legacy artifacts safely. Never touches
/// root-owned files, `/nix/store` targets, or dotfiles symlinks; never runs `sudo`.
pub fn cleanup(paths: &SystemPaths, dry_run: bool) -> CleanupOutcome {
    cleanup_with_options(paths, dry_run, false)
}

/// Remove/repair legacy artifacts. Always cleans user-writable safe artifacts
/// first without prompting. When `elevate` is true and safe unowned root-owned
/// shims remain, removes them via one `pkexec rm -f -- <verified_paths...>` call.
pub fn cleanup_with_options(paths: &SystemPaths, dry_run: bool, elevate: bool) -> CleanupOutcome {
    if paths.sysroot.is_some() {
        cleanup_with_providers(
            paths,
            dry_run,
            elevate,
            &NoopPackageOwnerProbe,
            &SystemPkexecRemover,
        )
    } else {
        let probe = SystemPackageOwnerProbe::detect();
        cleanup_with_providers(paths, dry_run, elevate, &probe, &SystemPkexecRemover)
    }
}

/// Full injectable entry point for deterministic unit tests covering package
/// ownership and elevated `pkexec` removal.
pub fn cleanup_with_providers(
    paths: &SystemPaths,
    dry_run: bool,
    elevate: bool,
    probe: &dyn PackageOwnerProbe,
    remover: &dyn ElevatedRemover,
) -> CleanupOutcome {
    let report = inspect_with_probe(paths, probe);
    let mut outcome = CleanupOutcome::default();
    let mut pending_elevated = Vec::new();

    for artifact in report.artifacts {
        if !artifact.is_user_auto_fixable() {
            if elevate && artifact.is_elevated_auto_fixable() {
                pending_elevated.push(artifact);
            } else {
                outcome.skipped_manual.push(artifact);
            }
            continue;
        }

        if dry_run {
            match artifact.kind {
                ArtifactKind::SystemdUnit => outcome.updated_paths.push(artifact.path),
                ArtifactKind::SystemdDropIn => outcome.updated_paths.push(artifact.path),
                _ => outcome.removed_paths.push(artifact.path),
            }
            continue;
        }

        let Ok(meta) = std::fs::symlink_metadata(&artifact.path) else {
            continue;
        };

        match artifact.kind {
            ArtifactKind::LegacyDirectory => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    outcome.errors.push(format!(
                        "Refusing to remove {}: expected a real directory, not a symlink",
                        artifact.path.display()
                    ));
                    continue;
                }
                match std::fs::remove_dir_all(&artifact.path) {
                    Ok(()) => outcome.removed_paths.push(artifact.path),
                    Err(e) => outcome
                        .errors
                        .push(format!("Failed to remove {}: {e}", artifact.path.display())),
                }
            }
            ArtifactKind::LegacyBinary
            | ArtifactKind::LegacyMarker
            | ArtifactKind::WrapperShim
            | ArtifactKind::DanglingSymlink
            | ArtifactKind::LegacySymlink => {
                if meta.is_dir() && !meta.file_type().is_symlink() {
                    outcome.errors.push(format!(
                        "Refusing to unlink directory {}",
                        artifact.path.display()
                    ));
                    continue;
                }
                match std::fs::remove_file(&artifact.path) {
                    Ok(()) => outcome.removed_paths.push(artifact.path),
                    Err(e) => outcome
                        .errors
                        .push(format!("Failed to remove {}: {e}", artifact.path.display())),
                }
            }
            ArtifactKind::SystemdUnit => {
                if meta.file_type().is_symlink() {
                    outcome.skipped_manual.push(artifact);
                    continue;
                }
                let sysroot_bin = paths.sysroot.as_ref().and_then(|root| {
                    std::fs::symlink_metadata(root.join("usr/bin/voxtype"))
                        .ok()
                        .map(|_| "/usr/bin/voxtype")
                });
                match super::systemd::regenerate_service_file_at_with_bin(
                    &artifact.path,
                    sysroot_bin,
                ) {
                    Ok(true) => {
                        outcome.updated_paths.push(artifact.path);
                        outcome.systemd_reload_needed = true;
                    }
                    Ok(false) => {}
                    Err(e) => outcome
                        .errors
                        .push(format!("Failed to update {}: {e}", artifact.path.display())),
                }
            }
            ArtifactKind::SystemdDropIn => {
                if meta.file_type().is_symlink() {
                    outcome.skipped_manual.push(artifact);
                    continue;
                }
                match clean_dropin_file(&artifact.path, paths) {
                    Ok(true) => {
                        outcome.updated_paths.push(artifact.path);
                        outcome.systemd_reload_needed = true;
                    }
                    Ok(false) => {
                        outcome.removed_paths.push(artifact.path);
                        outcome.systemd_reload_needed = true;
                    }
                    Err(e) => outcome
                        .errors
                        .push(format!("Failed to clean {}: {e}", artifact.path.display())),
                }
            }
            ArtifactKind::LaunchAgent => {
                outcome.skipped_manual.push(artifact);
            }
        }
    }

    if elevate && !pending_elevated.is_empty() {
        let verified = verified_elevated_removal_paths(paths, &pending_elevated);
        let verified_set: BTreeSet<PathBuf> = verified.iter().cloned().collect();
        let mut eligible_artifacts = Vec::new();
        for artifact in pending_elevated {
            if verified_set.contains(&artifact.path) {
                eligible_artifacts.push(artifact);
            } else {
                outcome.skipped_manual.push(artifact);
            }
        }

        if !verified.is_empty() {
            if dry_run {
                outcome.removed_paths.extend(verified);
            } else {
                match remover.remove_paths(&verified) {
                    ElevatedRemovalResult::Removed => {
                        outcome
                            .removed_paths
                            .extend(eligible_artifacts.into_iter().map(|a| a.path));
                    }
                    ElevatedRemovalResult::Unavailable(msg)
                    | ElevatedRemovalResult::Failed(msg) => {
                        outcome.errors.push(msg);
                        outcome.skipped_manual.extend(eligible_artifacts);
                    }
                }
            }
        }
    }

    outcome
}

/// Marker file path under `$XDG_STATE_HOME/voxtype/legacy-binary-notified`.
pub fn notification_marker_path(paths: &SystemPaths) -> PathBuf {
    paths.state_dir.join(NOTIFIED_MARKER_NAME)
}

/// Evaluate startup legacy binary notification with deduplication persisted in
/// `$XDG_STATE_HOME/voxtype/legacy-binary-notified`.
///
/// Clears the marker when no active unit/shim issues remain. Returns
/// `Some((title, body))` only when an active systemd unit/drop-in or active
/// `voxtype` shim/symlink points to a stale 1.x artifact and this exact set has
/// not already been notified.
pub fn startup_notification_if_needed(
    paths: &SystemPaths,
    report: &LegacyReport,
) -> Option<(String, String)> {
    let marker = notification_marker_path(paths);
    if !report.has_active_unit_or_shim() {
        let _ = std::fs::remove_file(&marker);
        return None;
    }

    let fp = report.fingerprint();
    if let Ok(prev) = std::fs::read_to_string(&marker) {
        if prev.trim() == fp {
            return None;
        }
    }

    if let Some(parent) = marker.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&marker, format!("{fp}\n"));

    let active_count = report
        .artifacts
        .iter()
        .filter(|a| {
            matches!(
                a.kind,
                ArtifactKind::WrapperShim
                    | ArtifactKind::DanglingSymlink
                    | ArtifactKind::LegacySymlink
                    | ArtifactKind::SystemdUnit
                    | ArtifactKind::SystemdDropIn
                    | ArtifactKind::LaunchAgent
            )
        })
        .count();

    let title = "Voxtype: 1.x binary or service override detected".to_string();
    let body = format!(
        "Found {active_count} leftover 1.x binary/shim/systemd configuration(s) from an upgrade. \
         Run `voxtype doctor` or `voxtype setup migrate --cleanup-binaries` to clean them up."
    );
    Some((title, body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn sysroot_paths() -> (tempfile::TempDir, SystemPaths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = SystemPaths::under_sysroot(dir.path(), Path::new("home/tester"));
        (dir, paths)
    }

    #[test]
    fn detects_all_legacy_binaries_and_excludes_companions() {
        let (dir, paths) = sysroot_paths();
        let lib = dir.path().join("usr/lib/voxtype");
        let bin = dir.path().join("usr/bin");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::create_dir_all(&bin).unwrap();

        let legacy_lib = [
            "voxtype-avx2",
            "voxtype-avx512",
            "voxtype-vulkan",
            "voxtype-baseline",
            "voxtype-native",
            "voxtype-wrapper.sh",
            "voxtype-onnx-avx2",
            "voxtype-onnx-cuda-13",
            "voxtype-parakeet-avx2",
            "voxtype-gguf-worker",
            "voxtype-gguf-worker-vulkan",
            "voxtype-aarch64-linux-gnu",
            "voxtype-1.2.0-linux-x86_64-avx2",
            "package-variants",
        ];
        for name in legacy_lib {
            std::fs::write(lib.join(name), b"stub").unwrap();
        }
        std::fs::create_dir_all(lib.join("cuda-12")).unwrap();
        std::fs::create_dir_all(lib.join("cuda-13")).unwrap();
        std::fs::create_dir_all(lib.join("migraphx")).unwrap();

        // Companion binaries + preserved share dirs MUST NEVER be flagged.
        for companion in COMPANION_BINARIES {
            std::fs::write(lib.join(companion), b"companion").unwrap();
            std::fs::write(bin.join(companion), b"companion").unwrap();
        }
        let share = dir.path().join("usr/share/voxtype");
        for preserved in PRESERVED_SHARE_DIRS {
            std::fs::create_dir_all(share.join(preserved)).unwrap();
        }

        let report = inspect(&paths);
        for name in legacy_lib {
            assert!(
                report.artifacts.iter().any(|a| a.path == lib.join(name)),
                "missing legacy artifact {name}"
            );
        }
        for sub in ["cuda-12", "cuda-13", "migraphx"] {
            assert!(
                report.artifacts.iter().any(|a| {
                    a.path == lib.join(sub) && a.kind == ArtifactKind::LegacyDirectory
                }),
                "missing legacy subdir {sub}"
            );
        }
        for companion in COMPANION_BINARIES {
            assert!(
                !report
                    .artifacts
                    .iter()
                    .any(|a| a.path.file_name().and_then(|s| s.to_str()) == Some(*companion)),
                "companion {companion} was falsely flagged!"
            );
        }
        assert!(report.artifacts.iter().all(|a| !a.writable_by_user));
        // Unowned root files/markers are eligible for elevated cleanup, while
        // root directories (cuda-12, cuda-13, migraphx) stay manual so
        // `pkexec rm -f` never runs recursive directory removal.
        for a in &report.artifacts {
            assert_eq!(a.owned_by_package, None);
            if a.kind == ArtifactKind::LegacyDirectory {
                assert!(!a.safe_auto_fix, "root dir must stay manual: {a:?}");
            } else {
                assert!(
                    a.safe_auto_fix && a.is_elevated_auto_fixable(),
                    "unowned root file should be elevated-fixable: {a:?}"
                );
            }
        }
    }

    #[test]
    fn active_bin_false_positive_guard_allows_valid_2_0_binary_and_symlinks() {
        let (dir, paths) = sysroot_paths();
        let usr_bin = dir.path().join("usr/bin");
        let local_bin = dir.path().join("home/tester/.local/bin");
        std::fs::create_dir_all(&usr_bin).unwrap();
        std::fs::create_dir_all(&local_bin).unwrap();

        // Real 2.0 ELF binary (or non-wrapper executable) at /usr/bin/voxtype
        std::fs::write(usr_bin.join("voxtype"), b"\x7fELF\x02\x01\x01\x00").unwrap();
        // Valid user symlink ~/.local/bin/voxtype -> /usr/bin/voxtype
        symlink(usr_bin.join("voxtype"), local_bin.join("voxtype")).unwrap();

        let report = inspect(&paths);
        assert!(
            report.is_empty(),
            "valid 2.0 binary & symlink must not be flagged: {:?}",
            report.artifacts
        );
    }

    #[test]
    fn detects_wrapper_shim_dangling_symlink_and_legacy_symlink() {
        let (dir, paths) = sysroot_paths();
        let usr_bin = dir.path().join("usr/bin");
        let usr_local_bin = dir.path().join("usr/local/bin");
        let local_bin = dir.path().join("home/tester/.local/bin");
        let lib = dir.path().join("usr/lib/voxtype");
        std::fs::create_dir_all(&usr_bin).unwrap();
        std::fs::create_dir_all(&usr_local_bin).unwrap();
        std::fs::create_dir_all(&local_bin).unwrap();
        std::fs::create_dir_all(&lib).unwrap();

        // 1. Wrapper script at /usr/bin/voxtype
        std::fs::write(
            usr_bin.join("voxtype"),
            "#!/bin/sh\nexport ORT_MIGRAPHX_MODEL_CACHE_PATH=/tmp/x\nexec /usr/lib/voxtype/migraphx/voxtype-onnx-migraphx \"$@\"\n",
        )
        .unwrap();

        // 2. Symlink to legacy binary at /usr/local/bin/voxtype
        std::fs::write(lib.join("voxtype-vulkan"), b"stub").unwrap();
        symlink(lib.join("voxtype-vulkan"), usr_local_bin.join("voxtype")).unwrap();

        // 3. Dangling symlink at ~/.local/bin/voxtype
        symlink(lib.join("voxtype-avx2"), local_bin.join("voxtype")).unwrap();

        let report = inspect(&paths);
        assert!(report.has_active_unit_or_shim());
        assert!(report
            .artifacts
            .iter()
            .any(|a| a.path == usr_bin.join("voxtype") && a.kind == ArtifactKind::WrapperShim));
        assert!(report
            .artifacts
            .iter()
            .any(|a| a.path == usr_local_bin.join("voxtype")
                && a.kind == ArtifactKind::LegacySymlink));
        assert!(report
            .artifacts
            .iter()
            .any(|a| a.path == local_bin.join("voxtype")
                && a.kind == ArtifactKind::DanglingSymlink
                && a.writable_by_user
                && a.safe_auto_fix));
    }

    #[test]
    fn nix_and_stow_symlinks_are_never_auto_fixed_and_keep_targets() {
        let (dir, paths) = sysroot_paths();
        let local_bin = dir.path().join("home/tester/.local/bin");
        let stow_dir = dir.path().join("home/tester/dotfiles/stow/voxtype");
        std::fs::create_dir_all(&local_bin).unwrap();
        std::fs::create_dir_all(&stow_dir).unwrap();
        let target = stow_dir.join("voxtype-avx2");
        std::fs::write(&target, b"managed").unwrap();

        symlink(&target, local_bin.join("voxtype-avx2")).unwrap();
        symlink(
            "/nix/store/000-voxtype-1.3.0/bin/voxtype-vulkan",
            local_bin.join("voxtype-vulkan"),
        )
        .unwrap();

        let report = inspect(&paths);
        assert_eq!(report.artifacts.len(), 2);
        for a in &report.artifacts {
            assert!(!a.safe_auto_fix, "{a:?}");
        }

        let outcome = cleanup(&paths, false);
        assert!(outcome.removed_paths.is_empty());
        assert_eq!(outcome.skipped_manual.len(), 2);
        assert!(target.exists());
        assert!(local_bin.join("voxtype-avx2").exists());
    }

    #[test]
    fn systemd_unit_and_dropin_cleanup_only_touches_user_writable_files() {
        let (dir, paths) = sysroot_paths();
        let user_systemd = dir.path().join("home/tester/.config/systemd/user");
        let dropin_dir = user_systemd.join("voxtype.service.d");
        let sys_lib = dir.path().join("usr/lib/voxtype");
        std::fs::create_dir_all(&dropin_dir).unwrap();
        std::fs::create_dir_all(&sys_lib).unwrap();
        std::fs::write(sys_lib.join("voxtype-vulkan"), b"old").unwrap();

        std::fs::write(
            user_systemd.join("voxtype.service"),
            "[Unit]\nDescription=Voxtype\n[Service]\nExecStart=/usr/lib/voxtype/voxtype-vulkan daemon\n",
        )
        .unwrap();
        std::fs::write(
            dropin_dir.join("10-gguf.conf"),
            "[Service]\nEnvironment=\"VOXTYPE_GGUF_WORKER=/usr/lib/voxtype/voxtype-gguf-worker\"\n",
        )
        .unwrap();
        std::fs::write(
            dropin_dir.join("20-gpu.conf"),
            "[Service]\nEnvironment=\"ORT_MIGRAPHX_MODEL_CACHE_PATH=/tmp/m\"\nEnvironment=\"VOXTYPE_VULKAN_DEVICE=amd\"\n",
        )
        .unwrap();

        let report = inspect(&paths);
        assert!(report.has_active_unit_or_shim());
        assert!(report
            .artifacts
            .iter()
            .any(|a| a.kind == ArtifactKind::SystemdUnit && a.safe_auto_fix));
        assert!(report
            .artifacts
            .iter()
            .any(|a| a.path == dropin_dir.join("10-gguf.conf") && a.safe_auto_fix));
        assert!(report
            .artifacts
            .iter()
            .any(|a| a.path == dropin_dir.join("20-gpu.conf") && a.safe_auto_fix));

        let outcome = cleanup(&paths, false);
        assert!(outcome.systemd_reload_needed);
        // Root-owned /usr/lib/voxtype/voxtype-vulkan must NOT be deleted!
        assert!(sys_lib.join("voxtype-vulkan").exists());
        assert_eq!(outcome.skipped_manual.len(), 1);
        // 10-gguf.conf had only obsolete settings -> deleted
        assert!(!dropin_dir.join("10-gguf.conf").exists());
        // 20-gpu.conf kept VOXTYPE_VULKAN_DEVICE=amd
        let gpu_conf = std::fs::read_to_string(dropin_dir.join("20-gpu.conf")).unwrap();
        assert!(gpu_conf.contains("VOXTYPE_VULKAN_DEVICE=amd"));
        assert!(!gpu_conf.contains("ORT_MIGRAPHX_MODEL_CACHE_PATH"));
        // voxtype.service regenerated without /usr/lib/voxtype/voxtype-vulkan
        let unit = std::fs::read_to_string(user_systemd.join("voxtype.service")).unwrap();
        assert!(!unit.contains("voxtype-vulkan"));
        assert!(unit.contains("ExecStart="));
    }

    #[test]
    fn startup_notification_deduplicates_via_state_marker() {
        let (dir, paths) = sysroot_paths();
        let usr_bin = dir.path().join("usr/bin");
        let user_systemd = dir.path().join("home/tester/.config/systemd/user");
        std::fs::create_dir_all(&usr_bin).unwrap();
        std::fs::create_dir_all(&user_systemd).unwrap();
        std::fs::write(usr_bin.join("voxtype"), b"\x7fELF").unwrap();
        std::fs::write(
            user_systemd.join("voxtype.service"),
            "[Service]\nExecStart=/usr/lib/voxtype/voxtype-avx2 daemon\n",
        )
        .unwrap();

        let report = inspect(&paths);
        assert!(startup_notification_if_needed(&paths, &report).is_some());
        // Second start with same findings is suppressed.
        assert!(startup_notification_if_needed(&paths, &report).is_none());
        assert!(notification_marker_path(&paths).exists());

        // Cleaning up clears the marker on next inspection.
        let _ = cleanup(&paths, false);
        let clean = inspect(&paths);
        assert!(startup_notification_if_needed(&paths, &clean).is_none());
        assert!(!notification_marker_path(&paths).exists());
    }

    #[test]
    fn cleanup_never_follows_directory_symlink() {
        let (dir, paths) = sysroot_paths();
        let user_lib = dir.path().join("home/tester/.local/lib/voxtype");
        let precious = dir.path().join("home/tester/precious");
        std::fs::create_dir_all(&user_lib).unwrap();
        std::fs::create_dir_all(&precious).unwrap();
        std::fs::write(precious.join("keep.txt"), b"safe").unwrap();
        symlink(&precious, user_lib.join("cuda-13")).unwrap();

        let outcome = cleanup(&paths, false);
        assert!(outcome.removed_paths.contains(&user_lib.join("cuda-13")));
        // Only the symlink in user_lib was unlinked; precious dir & file intact!
        assert!(!user_lib.join("cuda-13").exists());
        assert!(precious.join("keep.txt").exists());
    }

    #[test]
    fn cleanup_never_traverses_symlinked_lib_or_bin_dir() {
        let (dir, paths) = sysroot_paths();
        let user_lib_parent = dir.path().join("home/tester/.local/lib");
        let user_lib = user_lib_parent.join("voxtype");
        let precious_lib = dir.path().join("tmp/precious_lib");
        std::fs::create_dir_all(&user_lib_parent).unwrap();
        std::fs::create_dir_all(&precious_lib).unwrap();
        std::fs::write(precious_lib.join("voxtype-avx2"), b"keep").unwrap();
        std::fs::create_dir_all(precious_lib.join("cuda-12")).unwrap();
        std::fs::write(precious_lib.join("cuda-12/lib.so"), b"keep").unwrap();
        symlink(&precious_lib, &user_lib).unwrap();

        let outcome = cleanup(&paths, false);
        assert!(outcome.removed_paths.is_empty());
        assert!(precious_lib.join("voxtype-avx2").exists());
        assert!(precious_lib.join("cuda-12/lib.so").exists());
    }

    #[test]
    fn clean_dropin_drops_orphaned_exec_start_reset_when_legacy_exec_removed() {
        let (dir, paths) = sysroot_paths();
        let dropin_dir = dir
            .path()
            .join("home/tester/.config/systemd/user/voxtype.service.d");
        std::fs::create_dir_all(&dropin_dir).unwrap();
        let with_env = dropin_dir.join("10-override.conf");
        std::fs::write(
            &with_env,
            "[Service]\nExecStart=\nExecStart=/usr/lib/voxtype/voxtype-avx2 daemon\nEnvironment=\"VOXTYPE_VULKAN_DEVICE=amd\"\n",
        )
        .unwrap();
        let reset_only = dropin_dir.join("20-exec-only.conf");
        std::fs::write(
            &reset_only,
            "[Service]\nExecStart=\nExecStart=/usr/lib/voxtype/voxtype-avx2 daemon\n",
        )
        .unwrap();

        let outcome = cleanup(&paths, false);
        assert!(outcome.systemd_reload_needed);
        // 10-override.conf kept valid Environment line and dropped bare ExecStart= reset.
        let updated = std::fs::read_to_string(&with_env).unwrap();
        assert!(updated.contains("VOXTYPE_VULKAN_DEVICE=amd"), "{updated}");
        assert!(!updated.contains("ExecStart="), "{updated}");
        // 20-exec-only.conf had nothing left after dropping ExecStart= + legacy ExecStart -> deleted.
        assert!(!reset_only.exists());
    }

    #[test]
    fn deduplicates_usr_lib_and_usr_lib64_symlink_preferring_usr_lib() {
        let (dir, mut paths) = sysroot_paths();
        let usr_lib = dir.path().join("usr/lib/voxtype");
        std::fs::create_dir_all(&usr_lib).unwrap();
        // On Arch/Omarchy and Fedora, /usr/lib64 -> /usr/lib (relative "lib").
        symlink("lib", dir.path().join("usr/lib64")).unwrap();

        let files = [
            "voxtype-avx2",
            "voxtype-avx512",
            "voxtype-vulkan",
            "voxtype-rocm",
            "voxtype-cuda-12",
            "voxtype-gguf-worker",
            "package-variants",
        ];
        for name in files {
            std::fs::write(usr_lib.join(name), b"stub").unwrap();
        }

        // Standard order (/usr/lib before /usr/lib64): each physical file reported ONCE.
        let report = inspect(&paths);
        assert_eq!(
            report.artifacts.len(),
            files.len(),
            "duplicates reported across /usr/lib and /usr/lib64: {:?}",
            report.artifacts
        );
        for a in &report.artifacts {
            assert!(
                a.path.starts_with(&usr_lib),
                "expected /usr/lib display path, got {:?}",
                a.path
            );
        }

        // Reversed order (/usr/lib64 before /usr/lib): STILL deduplicated and STILL prefers /usr/lib!
        paths.system_lib_dirs = vec![
            dir.path().join("usr/lib64/voxtype"),
            dir.path().join("usr/lib/voxtype"),
        ];
        let reversed = inspect(&paths);
        assert_eq!(reversed.artifacts.len(), files.len());
        for a in &reversed.artifacts {
            assert!(
                a.path.starts_with(&usr_lib),
                "expected /usr/lib preferred over /usr/lib64 even when listed second, got {:?}",
                a.path
            );
        }
    }

    #[test]
    fn parses_pacman_dpkg_and_rpm_package_owners() {
        let pacman = parse_pacman_owner(
            "/usr/lib/voxtype/voxtype-avx512 is owned by voxtype-bin-rc 1.4.2.rc3-1\n",
        )
        .unwrap();
        assert_eq!(pacman.display, "voxtype-bin-rc 1.4.2.rc3-1");
        assert_eq!(pacman.package_name, "voxtype-bin-rc");
        assert_eq!(pacman.manager, PackageManager::Pacman);
        assert_eq!(
            parse_pacman_owner("error: No package owns /usr/lib/voxtype/foo"),
            None
        );

        let dpkg = parse_dpkg_owner("voxtype:amd64: /usr/lib/voxtype/voxtype-avx2\n").unwrap();
        assert_eq!(dpkg.display, "voxtype:amd64");
        assert_eq!(dpkg.package_name, "voxtype");
        assert_eq!(dpkg.manager, PackageManager::Dpkg);
        assert_eq!(
            parse_dpkg_owner("diversion by foo from: /usr/bin/voxtype\n"),
            None
        );

        let rpm = parse_rpm_owner("voxtype\tvoxtype-1.4.2-1.fc42\n").unwrap();
        assert_eq!(rpm.display, "voxtype-1.4.2-1.fc42");
        assert_eq!(rpm.package_name, "voxtype");
        assert_eq!(rpm.manager, PackageManager::Rpm);
        assert_eq!(
            parse_rpm_owner("file /usr/lib/voxtype/foo is not owned by any package\n"),
            None
        );
    }

    struct MapOwnerProbe(std::collections::HashMap<PathBuf, PackageOwner>);

    impl PackageOwnerProbe for MapOwnerProbe {
        fn owner_of(&self, path: &Path) -> Option<PackageOwner> {
            self.0.get(path).cloned()
        }
    }

    struct RecordingRemover {
        calls: std::cell::RefCell<Vec<Vec<PathBuf>>>,
        result: ElevatedRemovalResult,
        delete_files: bool,
    }

    impl ElevatedRemover for RecordingRemover {
        fn remove_paths(&self, verified_paths: &[PathBuf]) -> ElevatedRemovalResult {
            self.calls.borrow_mut().push(verified_paths.to_vec());
            if self.delete_files && self.result == ElevatedRemovalResult::Removed {
                for p in verified_paths {
                    let _ = std::fs::remove_file(p);
                }
            }
            self.result.clone()
        }
    }

    #[test]
    fn distinguishes_package_owned_vs_unowned_root_artifacts_and_guards_active_bin() {
        let (dir, paths) = sysroot_paths();
        let usr_lib = dir.path().join("usr/lib/voxtype");
        let usr_bin = dir.path().join("usr/bin");
        let local_bin = dir.path().join("home/tester/.local/bin");
        std::fs::create_dir_all(&usr_lib).unwrap();
        std::fs::create_dir_all(&usr_bin).unwrap();
        std::fs::create_dir_all(&local_bin).unwrap();

        // Package-owned 1.x binary under /usr/lib/voxtype
        std::fs::write(usr_lib.join("voxtype-avx512"), b"1.x").unwrap();
        // Unowned leftover 1.x binary & marker
        std::fs::write(usr_lib.join("voxtype-vulkan"), b"leftover").unwrap();
        std::fs::write(usr_lib.join("package-variants"), b"avx512\n").unwrap();
        // Unowned /usr/bin/voxtype symlink -> /usr/lib/voxtype/voxtype-avx512
        symlink(usr_lib.join("voxtype-avx512"), usr_bin.join("voxtype")).unwrap();

        let mut owners = std::collections::HashMap::new();
        owners.insert(
            PathBuf::from("/usr/lib/voxtype/voxtype-avx512"),
            PackageOwner {
                display: "voxtype-bin-rc 1.4.2.rc3-1".into(),
                package_name: "voxtype-bin-rc".into(),
                manager: PackageManager::Pacman,
            },
        );
        let probe = MapOwnerProbe(owners);

        // Case 1: NO other working voxtype binary exists -> /usr/bin/voxtype must NOT be auto-fixable!
        let report_no_other = inspect_with_probe(&paths, &probe);
        let owned = report_no_other
            .artifacts
            .iter()
            .find(|a| a.path == usr_lib.join("voxtype-avx512"))
            .unwrap();
        assert_eq!(
            owned.owned_by_package.as_deref(),
            Some("voxtype-bin-rc 1.4.2.rc3-1")
        );
        assert!(!owned.safe_auto_fix);
        assert!(!owned.writable_by_user);
        assert!(owned.detail.contains("voxtype-bin-rc 1.4.2.rc3-1"));
        assert!(owned
            .remediation_command
            .contains("sudo pacman -R voxtype-bin-rc"));

        let unowned_bin = report_no_other
            .artifacts
            .iter()
            .find(|a| a.path == usr_lib.join("voxtype-vulkan"))
            .unwrap();
        assert_eq!(unowned_bin.owned_by_package, None);
        assert!(!unowned_bin.writable_by_user);
        assert!(unowned_bin.safe_auto_fix);
        assert!(unowned_bin.is_elevated_auto_fixable());

        let active_without_backup = report_no_other
            .artifacts
            .iter()
            .find(|a| a.path == usr_bin.join("voxtype"))
            .unwrap();
        assert_eq!(active_without_backup.owned_by_package, None);
        assert!(
            !active_without_backup.safe_auto_fix,
            "must never delete sole non-dangling /usr/bin/voxtype"
        );

        // Case 2: Working 2.0 binary exists at ~/.local/bin/voxtype -> unowned /usr/bin/voxtype IS elevated-fixable!
        std::fs::write(local_bin.join("voxtype"), b"\x7fELF\x02\x01\x01\x00").unwrap();
        let report_with_backup = inspect_with_probe(&paths, &probe);
        let active_with_backup = report_with_backup
            .artifacts
            .iter()
            .find(|a| a.path == usr_bin.join("voxtype"))
            .unwrap();
        assert!(
            active_with_backup.safe_auto_fix && active_with_backup.is_elevated_auto_fixable(),
            "unowned legacy /usr/bin/voxtype should be elevated-fixable when 2.0 binary exists: {active_with_backup:?}"
        );
    }

    #[test]
    fn verified_elevated_paths_whitelists_safe_only_and_excludes_companions_and_owned() {
        let (dir, paths) = sysroot_paths();
        let usr_lib = dir.path().join("usr/lib/voxtype");
        let usr_bin = dir.path().join("usr/bin");
        let local_bin = dir.path().join("home/tester/.local/bin");
        let etc_dir = dir.path().join("etc");
        std::fs::create_dir_all(&usr_lib).unwrap();
        std::fs::create_dir_all(&usr_bin).unwrap();
        std::fs::create_dir_all(&local_bin).unwrap();
        std::fs::create_dir_all(&etc_dir).unwrap();

        let safe_legacy = usr_lib.join("voxtype-avx2");
        let companion = usr_lib.join("voxtype-osd");
        let companion_gtk = usr_lib.join("voxtype-meetings-gtk4");
        let owned = usr_lib.join("voxtype-avx512");
        let nix_link = usr_lib.join("voxtype-vulkan");
        let real_dir = usr_lib.join("cuda-13");
        let foreign = etc_dir.join("passwd");

        std::fs::write(&safe_legacy, b"old").unwrap();
        std::fs::write(&companion, b"osd").unwrap();
        std::fs::write(&companion_gtk, b"gtk").unwrap();
        std::fs::write(&owned, b"pkg").unwrap();
        symlink("/nix/store/000-voxtype-1.3.0/bin/voxtype-vulkan", &nix_link).unwrap();
        std::fs::create_dir_all(&real_dir).unwrap();
        std::fs::write(&foreign, b"root").unwrap();

        // Craft adversarial LegacyArtifact list trying to smuggle companions,
        // package-owned files, Nix symlinks, directories, and /etc/passwd.
        let crafted = vec![
            LegacyArtifact {
                kind: ArtifactKind::LegacyBinary,
                path: safe_legacy.clone(),
                detail: "safe".into(),
                writable_by_user: false,
                safe_auto_fix: true,
                remediation_command: "sudo rm -f ...".into(),
                owned_by_package: None,
            },
            LegacyArtifact {
                kind: ArtifactKind::LegacyBinary,
                path: companion,
                detail: "companion".into(),
                writable_by_user: false,
                safe_auto_fix: true,
                remediation_command: "".into(),
                owned_by_package: None,
            },
            LegacyArtifact {
                kind: ArtifactKind::LegacyBinary,
                path: companion_gtk,
                detail: "companion".into(),
                writable_by_user: false,
                safe_auto_fix: true,
                remediation_command: "".into(),
                owned_by_package: None,
            },
            LegacyArtifact {
                kind: ArtifactKind::LegacyBinary,
                path: owned,
                detail: "owned".into(),
                writable_by_user: false,
                safe_auto_fix: true,
                remediation_command: "".into(),
                owned_by_package: Some("voxtype-bin-rc 1.4.2-1".into()),
            },
            LegacyArtifact {
                kind: ArtifactKind::LegacySymlink,
                path: nix_link,
                detail: "nix".into(),
                writable_by_user: false,
                safe_auto_fix: true,
                remediation_command: "".into(),
                owned_by_package: None,
            },
            LegacyArtifact {
                kind: ArtifactKind::LegacyBinary,
                path: real_dir,
                detail: "dir".into(),
                writable_by_user: false,
                safe_auto_fix: true,
                remediation_command: "".into(),
                owned_by_package: None,
            },
            LegacyArtifact {
                kind: ArtifactKind::LegacyBinary,
                path: foreign,
                detail: "foreign".into(),
                writable_by_user: false,
                safe_auto_fix: true,
                remediation_command: "".into(),
                owned_by_package: None,
            },
        ];

        let verified = verified_elevated_removal_paths(&paths, &crafted);
        assert_eq!(verified, vec![safe_legacy.clone()]);

        let argv = build_elevated_rm_argv(&verified);
        let safe_legacy_str = safe_legacy.to_string_lossy();
        assert_eq!(argv, vec!["rm", "-f", "--", safe_legacy_str.as_ref()]);
    }

    #[test]
    fn elevated_cleanup_batches_single_call_and_preserves_user_cleanup_on_cancel() {
        let (dir, paths) = sysroot_paths();
        let usr_lib = dir.path().join("usr/lib/voxtype");
        let local_bin = dir.path().join("home/tester/.local/bin");
        std::fs::create_dir_all(&usr_lib).unwrap();
        std::fs::create_dir_all(&local_bin).unwrap();

        let user_stale = local_bin.join("voxtype-avx2");
        let root_unowned_a = usr_lib.join("voxtype-vulkan");
        let root_unowned_b = usr_lib.join("package-variants");
        let root_owned = usr_lib.join("voxtype-avx512");
        let companion = usr_lib.join("voxtype-osd");

        std::fs::write(&user_stale, b"user").unwrap();
        std::fs::write(&root_unowned_a, b"root-a").unwrap();
        std::fs::write(&root_unowned_b, b"root-b").unwrap();
        std::fs::write(&root_owned, b"pkg").unwrap();
        std::fs::write(&companion, b"osd").unwrap();

        let mut owners = std::collections::HashMap::new();
        owners.insert(
            PathBuf::from("/usr/lib/voxtype/voxtype-avx512"),
            PackageOwner {
                display: "voxtype-bin-rc 1.4.2.rc3-1".into(),
                package_name: "voxtype-bin-rc".into(),
                manager: PackageManager::Pacman,
            },
        );
        let probe = MapOwnerProbe(owners);

        // 1. Cancelled pkexec: user-writable file is still cleaned; root unowned + package-owned returned in skipped_manual.
        let cancelled = RecordingRemover {
            calls: std::cell::RefCell::new(Vec::new()),
            result: ElevatedRemovalResult::Failed("cancelled".into()),
            delete_files: false,
        };
        let out_cancel = cleanup_with_providers(&paths, false, true, &probe, &cancelled);
        assert!(!user_stale.exists(), "user-writable cleanup must succeed");
        assert!(out_cancel.removed_paths.contains(&user_stale));
        assert_eq!(cancelled.calls.borrow().len(), 1, "one batched pkexec call");
        assert_eq!(cancelled.calls.borrow()[0].len(), 2);
        assert!(root_unowned_a.exists());
        assert!(root_unowned_b.exists());
        assert!(root_owned.exists());
        assert!(companion.exists());
        assert_eq!(out_cancel.skipped_manual.len(), 3);
        assert_eq!(out_cancel.errors, vec!["cancelled".to_string()]);

        // 2. Successful pkexec: unowned root files removed in one call, package-owned + companion untouched!
        let ok_remover = RecordingRemover {
            calls: std::cell::RefCell::new(Vec::new()),
            result: ElevatedRemovalResult::Removed,
            delete_files: true,
        };
        let out_ok = cleanup_with_providers(&paths, false, true, &probe, &ok_remover);
        assert!(out_ok.errors.is_empty(), "{:?}", out_ok.errors);
        assert_eq!(ok_remover.calls.borrow().len(), 1);
        assert!(!root_unowned_a.exists());
        assert!(!root_unowned_b.exists());
        assert!(
            root_owned.exists(),
            "package-owned file must NEVER be deleted"
        );
        assert!(companion.exists(), "companion binary must NEVER be deleted");
        assert_eq!(out_ok.skipped_manual.len(), 1);
        assert_eq!(
            out_ok.skipped_manual[0].owned_by_package.as_deref(),
            Some("voxtype-bin-rc 1.4.2.rc3-1")
        );
    }

    #[test]
    fn arch_unified_lib_voxtype_symlink_is_not_flagged_as_legacy() {
        let dir = tempfile::tempdir().unwrap();
        let paths = SystemPaths::under_sysroot(dir.path(), Path::new("/home/tester"));
        let usr_bin = dir.path().join("usr/bin");
        let usr_lib = dir.path().join("usr/lib/voxtype");
        std::fs::create_dir_all(&usr_bin).unwrap();
        std::fs::create_dir_all(&usr_lib).unwrap();

        // Arch/Omarchy unified 2.0 layout: /usr/lib/voxtype/voxtype + /usr/bin/voxtype symlink
        std::fs::write(usr_lib.join("voxtype"), b"\x7fELF-unified-2.0").unwrap();
        std::os::unix::fs::symlink(
            Path::new("/usr/lib/voxtype/voxtype"),
            usr_bin.join("voxtype"),
        )
        .unwrap();

        let report = inspect_with_probe(&paths, &MapOwnerProbe(Default::default()));
        assert!(
            report.artifacts.is_empty(),
            "unified 2.0 /usr/bin/voxtype -> /usr/lib/voxtype/voxtype must not be flagged: {:?}",
            report.artifacts
        );
        assert!(is_working_voxtype_binary(&paths, &usr_bin.join("voxtype")));
    }
}
