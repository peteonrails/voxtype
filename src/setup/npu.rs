//! NPU backend management for voxtype
//!
//! Manages Intel NPU acceleration via OpenVINO. Unlike GPU (which switches binaries
//! via symlinks), NPU is config-driven: it sets `engine = "openvino"` in config.toml
//! and uses the same binary compiled with the `openvino-whisper` feature.

use crate::config::Config;
use std::fs::OpenOptions;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const DEFAULT_OPENVINO_MODEL: &str = "base.en-int8";

/// Access state for a kernel device node (`/dev/fastrpc-cdsp`, `/dev/dma_heap/system`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceNodeState {
    Present,
    Missing,
    PermissionDenied,
    Error(String),
}

impl DeviceNodeState {
    pub fn tag(&self) -> &'static str {
        match self {
            DeviceNodeState::Present => "present",
            DeviceNodeState::Missing => "missing",
            DeviceNodeState::PermissionDenied => "not permitted",
            DeviceNodeState::Error(_) => "error",
        }
    }
}

/// State of the Qualcomm Hexagon CDSP remote processor in `/sys/class/remoteproc`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteprocState {
    Running(String),
    Stopped { name: String, state: String },
    Missing,
    PermissionDenied(String),
}

/// Probed Qualcomm Hexagon NPU (cDSP) status on Snapdragon Linux devices (#1278).
///
/// Separate from Intel NPU (`/dev/accel` + `intel_vpu` + OpenVINO): a detected
/// Qualcomm Hexagon NPU is never assumed to work with the Intel NPU path, and is
/// reported as detected rather than proven usable until real inference has run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexagonNpuStatus {
    pub detected: bool,
    pub soc: Option<String>,
    pub fastrpc_node: Option<PathBuf>,
    pub fastrpc_state: DeviceNodeState,
    pub dma_heap_state: DeviceNodeState,
    pub remoteproc: RemoteprocState,
    pub libcdsprpc_loaded: bool,
    pub dsp_arch: Option<u32>,
    pub skel_available: bool,
    pub skel_path: Option<PathBuf>,
    pub auto_eligible: bool,
    pub proven_usable: bool,
}

impl HexagonNpuStatus {
    /// Display label for the detected NPU.
    pub fn label(&self) -> String {
        match &self.soc {
            Some(soc) => format!("Qualcomm Hexagon NPU ({soc})"),
            None => "Qualcomm Hexagon NPU (cDSP)".to_string(),
        }
    }

    /// Plain reasons and remediation hints for every check that blocks use.
    pub fn issues(&self) -> Vec<(String, Option<String>)> {
        let mut out = Vec::new();
        match &self.fastrpc_state {
            DeviceNodeState::Present => {}
            DeviceNodeState::Missing => out.push((
                "NPU device node (/dev/fastrpc-cdsp) is missing".to_string(),
                Some("Ensure the qcom_fastrpc kernel driver is enabled and loaded".to_string()),
            )),
            DeviceNodeState::PermissionDenied => out.push((
                format!(
                    "NPU device node ({}) is not permitted for this user",
                    self.fastrpc_node
                        .as_deref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "/dev/fastrpc-cdsp".to_string())
                ),
                Some(
                    "Add your user to the fastrpc/video/render group or install a udev rule granting read/write access"
                        .to_string(),
                ),
            )),
            DeviceNodeState::Error(e) => out.push((
                format!("NPU device node could not be opened: {e}"),
                None,
            )),
        }

        match &self.dma_heap_state {
            DeviceNodeState::Present => {}
            DeviceNodeState::Missing => out.push((
                "Shared DMA heap (/dev/dma_heap/system) is missing".to_string(),
                Some("Enable CONFIG_DMABUF_HEAPS_SYSTEM in the kernel".to_string()),
            )),
            DeviceNodeState::PermissionDenied => out.push((
                "Shared DMA heap (/dev/dma_heap/system) is not permitted for this user".to_string(),
                Some(
                    "Add your user to the video/render group or install a udev rule for /dev/dma_heap/system"
                        .to_string(),
                ),
            )),
            DeviceNodeState::Error(e) => out.push((
                format!("Shared DMA heap (/dev/dma_heap/system) could not be opened: {e}"),
                None,
            )),
        }

        match &self.remoteproc {
            RemoteprocState::Running(_) => {}
            RemoteprocState::Stopped { name, state } => out.push((
                format!("Hexagon remote processor ({name}) is stopped (state: {state})"),
                Some(
                    "Check that the Qualcomm cDSP firmware is installed and start the remoteproc device"
                        .to_string(),
                ),
            )),
            RemoteprocState::Missing => out.push((
                "Hexagon remote processor (remoteproc cDSP) is missing".to_string(),
                Some("Verify Qualcomm remoteproc drivers and firmware are installed".to_string()),
            )),
            RemoteprocState::PermissionDenied(path) => out.push((
                format!("Hexagon remote processor state ({path}) is not permitted"),
                Some("Check sysfs permissions on /sys/class/remoteproc".to_string()),
            )),
        }

        if !self.libcdsprpc_loaded {
            out.push((
                "Qualcomm FastRPC userspace library (libcdsprpc.so) is missing".to_string(),
                Some("Install the Qualcomm FastRPC userspace runtime (fastrpc)".to_string()),
            ));
        }

        if !self.skel_available {
            let arch = self.dsp_arch.unwrap_or(73);
            out.push((
                format!("Hexagon HVX DSP skeleton (libvoxasr_htp_v{arch}.so) is unavailable"),
                Some(format!(
                    "Install libvoxasr_htp_v{arch}.so in /usr/lib/voxtype or set ADSP_LIBRARY_PATH / VOXASR_HEXAGON_SKEL_DIR"
                )),
            ));
        }

        out
    }

    /// True when the kernel driver, permissions, FastRPC library, and DSP
    /// skeleton are all ready for explicit Hexagon execution.
    pub fn driver_and_skel_ready(&self) -> bool {
        self.detected && self.issues().is_empty()
    }

    /// Mark the NPU as proven usable when the running daemon is verified
    /// executing on the Hexagon backend.
    pub fn with_active_accel(mut self, report: &super::accel::AccelReport) -> Self {
        if report.state == super::accel::AccelState::Gpu && report.backend == Some("hexagon") {
            self.proven_usable = true;
        }
        self
    }

    /// Structured JSON representation for `voxtype info accel --json`.
    pub fn to_json(&self) -> serde_json::Value {
        let issues: Vec<serde_json::Value> = self
            .issues()
            .into_iter()
            .map(|(reason, fix)| {
                serde_json::json!({
                    "reason": reason,
                    "fix": fix,
                })
            })
            .collect();
        let remoteproc = match &self.remoteproc {
            RemoteprocState::Running(name) => serde_json::json!({"state": "running", "name": name}),
            RemoteprocState::Stopped { name, state } => {
                serde_json::json!({"state": state, "name": name})
            }
            RemoteprocState::Missing => serde_json::json!({"state": "missing"}),
            RemoteprocState::PermissionDenied(path) => {
                serde_json::json!({"state": "not permitted", "path": path})
            }
        };
        serde_json::json!({
            "detected": self.detected,
            "label": self.label(),
            "soc": self.soc,
            "dsp_arch": self.dsp_arch,
            "fastrpc_node": self.fastrpc_node.as_ref().map(|p| p.display().to_string()),
            "fastrpc_state": self.fastrpc_state.tag(),
            "dma_heap_state": self.dma_heap_state.tag(),
            "remoteproc": remoteproc,
            "libcdsprpc_loaded": self.libcdsprpc_loaded,
            "skel_available": self.skel_available,
            "skel_path": self.skel_path.as_ref().map(|p| p.display().to_string()),
            "auto_eligible": self.auto_eligible,
            "proven_usable": self.proven_usable,
            "summary": self.summary_line(),
            "issues": issues,
        })
    }

    /// Concise single-line summary for `voxtype info` and setup.
    pub fn summary_line(&self) -> String {
        if !self.detected {
            return "not detected".to_string();
        }
        let issues = self.issues();
        if !issues.is_empty() {
            return format!("{}: detected, not usable ({})", self.label(), issues[0].0);
        }
        if self.proven_usable {
            format!("{}: active (verified on Hexagon cDSP)", self.label())
        } else {
            format!(
                "{}: ready (opt-in via [inference] device = \"hexagon\"; not yet proven usable until a real inference has run on it)",
                self.label()
            )
        }
    }
}

fn check_rw_node(path: &Path) -> DeviceNodeState {
    if !path.exists() {
        return DeviceNodeState::Missing;
    }
    match OpenOptions::new().read(true).write(true).open(path) {
        Ok(_) => DeviceNodeState::Present,
        Err(e) if e.kind() == ErrorKind::PermissionDenied => DeviceNodeState::PermissionDenied,
        Err(e) => DeviceNodeState::Error(e.to_string()),
    }
}

fn read_trimmed(path: &Path) -> Result<Option<String>, ErrorKind> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.kind()),
    }
}

fn is_cdsp_token(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.contains("cdsp") || lower.contains("hexagon")
}

fn probe_cdsp_remoteproc(remoteproc_dir: &Path) -> RemoteprocState {
    let entries = match std::fs::read_dir(remoteproc_dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::PermissionDenied => {
            return RemoteprocState::PermissionDenied(remoteproc_dir.display().to_string());
        }
        Err(_) => return RemoteprocState::Missing,
    };

    let mut dirs: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("remoteproc"))
        })
        .collect();
    dirs.sort();

    for dir in dirs {
        let name = read_trimmed(&dir.join("name")).ok().flatten();
        let firmware = read_trimmed(&dir.join("firmware")).ok().flatten();
        let matched = name.as_deref().is_some_and(is_cdsp_token)
            || firmware.as_deref().is_some_and(is_cdsp_token);
        if !matched {
            continue;
        }
        let label = name.or(firmware).unwrap_or_else(|| "cdsp".to_string());
        let state_path = dir.join("state");
        match read_trimmed(&state_path) {
            Ok(Some(state)) if state.eq_ignore_ascii_case("running") => {
                return RemoteprocState::Running(label);
            }
            Ok(Some(state)) => {
                return RemoteprocState::Stopped { name: label, state };
            }
            Ok(None) => {
                return RemoteprocState::Stopped {
                    name: label,
                    state: "unknown".to_string(),
                };
            }
            Err(ErrorKind::PermissionDenied) => {
                return RemoteprocState::PermissionDenied(state_path.display().to_string());
            }
            Err(_) => {
                return RemoteprocState::Stopped {
                    name: label,
                    state: "unreadable".to_string(),
                };
            }
        }
    }

    RemoteprocState::Missing
}

/// Probe Qualcomm Hexagon NPU status using custom filesystem roots (for fixture tests).
pub fn probe_hexagon_npu_at(
    dev_dir: &Path,
    remoteproc_dir: &Path,
    soc0_dir: &Path,
    libcdsprpc_loaded: bool,
) -> HexagonNpuStatus {
    let soc_family = read_trimmed(&soc0_dir.join("family")).ok().flatten();
    let soc_machine = read_trimmed(&soc0_dir.join("machine")).ok().flatten();
    let soc =
        voxasr::hexagon::classify_snapdragon_soc(soc_family.as_deref(), soc_machine.as_deref());

    let (fastrpc_node, fastrpc_state) = {
        let primary = dev_dir.join("fastrpc-cdsp");
        let secure = dev_dir.join("fastrpc-cdsp-secure");
        if primary.exists() {
            let st = check_rw_node(&primary);
            (Some(primary), st)
        } else if secure.exists() {
            let st = check_rw_node(&secure);
            (Some(secure), st)
        } else {
            (None, DeviceNodeState::Missing)
        }
    };

    let dma_heap_state = check_rw_node(&dev_dir.join("dma_heap/system"));
    let remoteproc = probe_cdsp_remoteproc(remoteproc_dir);

    let detected =
        fastrpc_node.is_some() || !matches!(remoteproc, RemoteprocState::Missing) || soc.is_some();

    let (dsp_arch, skel_available, skel_path, auto_eligible) = if detected {
        let arch = voxasr::hexagon::abi::infer_dsp_arch(soc_machine.as_deref());
        let on_disk = voxasr::hexagon::abi::find_skel_on_disk(arch);
        let embedded_ok = voxasr::hexagon::abi::validate_skel_elf(
            voxasr::hexagon::abi::embedded_skel(arch),
            arch,
        )
        .is_ok();
        let auto_env = std::env::var("VOXASR_HEXAGON_AUTO").is_ok_and(|v| v == "1");
        (
            Some(arch),
            on_disk.is_some() || embedded_ok,
            on_disk,
            auto_env,
        )
    } else {
        (None, false, None, false)
    };

    HexagonNpuStatus {
        detected,
        soc,
        fastrpc_node,
        fastrpc_state,
        dma_heap_state,
        remoteproc,
        libcdsprpc_loaded,
        dsp_arch,
        skel_available,
        skel_path,
        auto_eligible,
        proven_usable: false,
    }
}

/// Detect a Qualcomm Hexagon NPU on the running Linux host.
pub fn probe_hexagon_npu() -> HexagonNpuStatus {
    #[cfg(target_os = "linux")]
    {
        let lib_loaded = voxasr::hexagon::fastrpc::probe_libcdsprpc().loaded;
        probe_hexagon_npu_at(
            Path::new("/dev"),
            Path::new("/sys/class/remoteproc"),
            Path::new("/sys/devices/soc0"),
            lib_loaded,
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        HexagonNpuStatus {
            detected: false,
            soc: None,
            fastrpc_node: None,
            fastrpc_state: DeviceNodeState::Missing,
            dma_heap_state: DeviceNodeState::Missing,
            remoteproc: RemoteprocState::Missing,
            libcdsprpc_loaded: false,
            dsp_arch: None,
            skel_available: false,
            skel_path: None,
            auto_eligible: false,
            proven_usable: false,
        }
    }
}

/// Print detailed Qualcomm Hexagon NPU status lines (used by `voxtype setup npu --status`).
pub fn print_hexagon_status(hex: &HexagonNpuStatus) {
    println!("\nQualcomm Hexagon NPU:");
    if !hex.detected {
        super::print_info("No Qualcomm Hexagon NPU detected");
        return;
    }

    super::print_info(&hex.summary_line());

    let fastrpc_label = hex
        .fastrpc_node
        .as_deref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "/dev/fastrpc-cdsp".to_string());
    match &hex.fastrpc_state {
        DeviceNodeState::Present => {
            super::print_success(&format!("FastRPC device ({fastrpc_label}): present"))
        }
        DeviceNodeState::Missing => {
            super::print_failure(&format!("FastRPC device ({fastrpc_label}): missing"))
        }
        DeviceNodeState::PermissionDenied => {
            super::print_failure(&format!("FastRPC device ({fastrpc_label}): not permitted"))
        }
        DeviceNodeState::Error(e) => {
            super::print_failure(&format!("FastRPC device ({fastrpc_label}): {e}"))
        }
    }

    match &hex.dma_heap_state {
        DeviceNodeState::Present => {
            super::print_success("Shared DMA heap (/dev/dma_heap/system): present")
        }
        DeviceNodeState::Missing => {
            super::print_failure("Shared DMA heap (/dev/dma_heap/system): missing")
        }
        DeviceNodeState::PermissionDenied => {
            super::print_failure("Shared DMA heap (/dev/dma_heap/system): not permitted")
        }
        DeviceNodeState::Error(e) => {
            super::print_failure(&format!("Shared DMA heap (/dev/dma_heap/system): {e}"))
        }
    }

    match &hex.remoteproc {
        RemoteprocState::Running(name) => {
            super::print_success(&format!("Remote processor ({name}): running"))
        }
        RemoteprocState::Stopped { name, state } => {
            super::print_failure(&format!("Remote processor ({name}): stopped ({state})"))
        }
        RemoteprocState::Missing => super::print_failure("Remote processor (cDSP): missing"),
        RemoteprocState::PermissionDenied(path) => {
            super::print_failure(&format!("Remote processor ({path}): not permitted"))
        }
    }

    if hex.libcdsprpc_loaded {
        super::print_success("FastRPC runtime (libcdsprpc.so): loaded");
    } else {
        super::print_failure("FastRPC runtime (libcdsprpc.so): missing");
    }

    if let Some(arch) = hex.dsp_arch {
        if let Some(path) = &hex.skel_path {
            super::print_success(&format!("HVX DSP skeleton (v{arch}): {}", path.display()));
        } else if hex.skel_available {
            super::print_success(&format!(
                "HVX DSP skeleton (v{arch}): embedded (override via /usr/lib/voxtype or ADSP_LIBRARY_PATH)"
            ));
        } else {
            super::print_failure(&format!("HVX DSP skeleton (v{arch}): missing"));
        }
    }

    if hex.driver_and_skel_ready() {
        if hex.proven_usable {
            super::print_success("Active execution: daemon is running on the Hexagon cDSP");
        } else if hex.auto_eligible {
            super::print_info("Selection mode: auto-eligible (VOXASR_HEXAGON_AUTO=1)");
        } else {
            super::print_info(
                "Selection mode: opt-in (auto stays on CPU until benchmarked; set [inference] device = \"hexagon\" or gguf_backend = \"hexagon\")",
            );
        }
    }

    for (reason, fix) in hex.issues() {
        super::print_warning(&reason);
        if let Some(fix) = fix {
            super::print_info(&format!("Fix: {fix}"));
        }
    }

    super::print_info(
        "Note: Qualcomm Hexagon NPUs are separate from Intel NPUs (OpenVINO) and do not use the Intel NPU path.",
    );
}

/// Check if NPU hardware is present (/dev/accel/accel* devices)
fn detect_npu_hardware() -> bool {
    Path::new("/dev/accel").is_dir()
        && std::fs::read_dir("/dev/accel")
            .map(|entries| {
                entries.filter_map(|e| e.ok()).any(|e| {
                    e.file_name()
                        .to_str()
                        .map(|n| n.starts_with("accel"))
                        .unwrap_or(false)
                })
            })
            .unwrap_or(false)
}

/// Check if the intel-npu-driver kernel module is loaded
fn check_npu_driver() -> bool {
    Path::new("/sys/module/intel_vpu").exists()
}

/// Check if an OpenVINO model is already downloaded
fn has_openvino_model() -> bool {
    let models_dir = Config::models_dir();
    if let Some(dir_name) = super::model::openvino_dir_name(DEFAULT_OPENVINO_MODEL) {
        let model_path = models_dir.join(dir_name);
        super::model::validate_openvino_model(&model_path).is_ok()
    } else {
        false
    }
}

/// Update the engine field in config.toml to a specific value, preserving everything else
fn update_engine_in_config(content: &str, engine: &str) -> String {
    let mut result = String::new();
    let mut engine_updated = false;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("engine") && trimmed.contains('=') && !trimmed.starts_with('[') {
            result.push_str(&format!("engine = \"{}\"\n", engine));
            engine_updated = true;
        } else {
            result.push_str(line);
            result.push('\n');
        }
    }

    // If no engine line existed, don't add one -- set_openvino_config handles that for enable
    if !engine_updated && engine == "whisper" {
        // Nothing to do: there was no engine line, and the default is already whisper
    }

    // Preserve trailing newline behavior
    if !content.ends_with('\n') && result.ends_with('\n') {
        result.pop();
    }

    result
}

/// Show NPU hardware and configuration status
pub fn show_status() {
    println!("NPU Status\n");

    // Hardware detection
    println!("Hardware:");
    if detect_npu_hardware() {
        super::print_success("NPU device detected (/dev/accel/)");
    } else {
        super::print_failure("No NPU device found (/dev/accel/)");
    }

    if check_npu_driver() {
        super::print_success("intel_vpu kernel module loaded");
    } else {
        super::print_failure("intel_vpu kernel module not loaded");
        super::print_info("Install intel-npu-driver and reboot");
    }

    // Feature check
    println!("\nBuild:");
    if cfg!(feature = "openvino-whisper") {
        super::print_success("openvino-whisper feature compiled in");
    } else {
        super::print_failure("openvino-whisper feature not compiled");
        super::print_info(
            "Install a build with openvino-whisper enabled, or rebuild with --features openvino-whisper",
        );
    }

    // Config check
    println!("\nConfiguration:");
    if let Some(config_path) = Config::default_path() {
        if config_path.exists() {
            if let Ok(content) = std::fs::read_to_string(&config_path) {
                let engine_is_openvino = content.lines().any(|line| {
                    let trimmed = line.trim();
                    trimmed.starts_with("engine")
                        && trimmed.contains("openvino")
                        && !trimmed.starts_with('#')
                        && !trimmed.starts_with('[')
                });
                if engine_is_openvino {
                    super::print_success("Engine set to OpenVINO");
                } else {
                    super::print_info("Engine is not set to OpenVINO");
                }
            }
        }
    }

    // Model check
    if has_openvino_model() {
        super::print_success(&format!(
            "Default OpenVINO model ({}) installed",
            DEFAULT_OPENVINO_MODEL
        ));
    } else {
        super::print_info(&format!(
            "Default OpenVINO model ({}) not installed",
            DEFAULT_OPENVINO_MODEL
        ));
    }

    let cfg = crate::config::load_config(None).unwrap_or_default();
    let accel_report = super::accel::report(&cfg);
    let hex = probe_hexagon_npu().with_active_accel(&accel_report);
    if hex.detected {
        print_hexagon_status(&hex);
    }
}

/// Enable NPU acceleration
pub fn enable() -> anyhow::Result<()> {
    #[cfg(not(feature = "openvino-whisper"))]
    {
        anyhow::bail!(
            "NPU support needs the openvino-whisper feature, which this voxtype binary \
             was built without.\n\
             To fix this, {}.",
            super::install_hint::hint(super::install_hint::Need::Feature("openvino"))
        );
    }

    #[cfg(feature = "openvino-whisper")]
    {
        println!("Enabling NPU acceleration (OpenVINO)...\n");

        // Check hardware (warn, don't fail)
        if detect_npu_hardware() {
            super::print_success("NPU device detected");
        } else {
            super::print_warning(
                "No NPU device found at /dev/accel/. OpenVINO will fall back to CPU.\n       \
                 If you have an Intel NPU, ensure intel-npu-driver is installed and reboot.",
            );
        }

        if !check_npu_driver() {
            super::print_warning(
                "intel_vpu kernel module not loaded.\n       \
                 Install intel-npu-driver and reboot to use NPU hardware.",
            );
        }

        // Download default model if needed
        if !has_openvino_model() {
            println!();
            super::model::download_openvino_model(DEFAULT_OPENVINO_MODEL)?;
        } else {
            super::print_success(&format!(
                "OpenVINO model '{}' already installed",
                DEFAULT_OPENVINO_MODEL
            ));
        }

        // Update config to use OpenVINO engine on the NPU. Persisting the
        // device matters: the compile below caches an NPU blob, and a config
        // left on another device would never use it.
        super::model::set_openvino_config(DEFAULT_OPENVINO_MODEL)?;
        super::model::set_openvino_device("NPU")?;
        super::print_success("Config updated: engine = \"openvino\", device = \"NPU\"");
        super::model::print_openvino_installation_guidance("NPU");

        // Compile the NPU cache blob now that the config opts into NPU, so
        // the first recording doesn't absorb a multi-minute wait. Skipped
        // when the blob already exists; warns and continues on failure.
        let config = crate::config::load_config(None).unwrap_or_default();
        super::model::prepare_openvino_model(DEFAULT_OPENVINO_MODEL, &config);

        println!();
        println!("NPU acceleration enabled (OpenVINO engine).");
        println!();
        println!("Restart voxtype to apply:");
        println!("  systemctl --user restart voxtype");

        Ok(())
    }
}

/// Disable NPU acceleration (revert to Whisper engine)
pub fn disable() -> anyhow::Result<()> {
    if let Some(config_path) = Config::default_path() {
        if config_path.exists() {
            let content = std::fs::read_to_string(&config_path)?;
            let updated = update_engine_in_config(&content, "whisper");
            std::fs::write(&config_path, updated)?;
            super::print_success("Config updated: engine = \"whisper\"");
        } else {
            super::print_info("No config file found, nothing to disable");
        }
    } else {
        anyhow::bail!("Could not determine config path");
    }

    println!();
    println!("NPU acceleration disabled (reverted to Whisper engine).");
    println!("The [openvino] config section has been preserved for easy re-enable.");
    println!();
    println!("Restart voxtype to apply:");
    println!("  systemctl --user restart voxtype");

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_update_engine_to_whisper() {
        let config = r#"engine = "openvino"

[whisper]
model = "base.en"

[openvino]
model = "base.en-int8"
"#;
        let result = update_engine_in_config(config, "whisper");
        assert!(result.contains("engine = \"whisper\""));
        assert!(!result.contains("engine = \"openvino\""));
        // openvino section preserved
        assert!(result.contains("[openvino]"));
        assert!(result.contains("model = \"base.en-int8\""));
    }

    #[test]
    fn test_update_engine_to_openvino() {
        let config = r#"engine = "whisper"

[whisper]
model = "base.en"
"#;
        let result = update_engine_in_config(config, "openvino");
        assert!(result.contains("engine = \"openvino\""));
        assert!(!result.contains("engine = \"whisper\""));
    }

    #[test]
    fn test_update_engine_no_engine_line() {
        let config = r#"[whisper]
model = "base.en"
"#;
        let result = update_engine_in_config(config, "whisper");
        // No engine line existed, and we're setting to whisper (the default) -- no change
        assert!(!result.contains("engine ="));
        assert!(result.contains("[whisper]"));
    }

    #[test]
    fn test_update_engine_preserves_comments() {
        let config = r#"# Main config
engine = "openvino"

# Whisper settings
[whisper]
model = "base.en"
"#;
        let result = update_engine_in_config(config, "whisper");
        assert!(result.contains("# Main config"));
        assert!(result.contains("# Whisper settings"));
        assert!(result.contains("engine = \"whisper\""));
    }

    #[test]
    fn test_detect_npu_hardware_returns_false_without_device() {
        // In test/CI environments, /dev/accel typically doesn't exist
        // This just verifies the function doesn't panic
        let _result = detect_npu_hardware();
    }

    #[test]
    fn test_check_npu_driver_returns_false_without_module() {
        // In test/CI environments, intel_vpu module typically isn't loaded
        let _result = check_npu_driver();
    }

    fn make_hexagon_fixture() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let dev = root.path().join("dev");
        let rproc = root.path().join("remoteproc");
        let soc0 = root.path().join("soc0");
        std::fs::create_dir_all(dev.join("dma_heap")).unwrap();
        std::fs::create_dir_all(&rproc).unwrap();
        std::fs::create_dir_all(&soc0).unwrap();
        (root, dev, rproc, soc0)
    }

    #[test]
    fn hexagon_all_present_is_detected_not_yet_proven_usable() {
        let (_root, dev, rproc, soc0) = make_hexagon_fixture();
        std::fs::write(soc0.join("family"), "Snapdragon\n").unwrap();
        std::fs::write(soc0.join("machine"), "X1E80100\n").unwrap();
        std::fs::write(dev.join("fastrpc-cdsp"), b"").unwrap();
        std::fs::write(dev.join("dma_heap/system"), b"").unwrap();
        let rp = rproc.join("remoteproc1");
        std::fs::create_dir_all(&rp).unwrap();
        std::fs::write(rp.join("name"), "qcom,x1e80100-cdsp-pas\n").unwrap();
        std::fs::write(rp.join("state"), "running\n").unwrap();

        let status = probe_hexagon_npu_at(&dev, &rproc, &soc0, true);
        assert!(status.detected);
        assert_eq!(status.dsp_arch, Some(73));
        assert!(status.skel_available);
        assert_eq!(status.fastrpc_state, DeviceNodeState::Present);
        assert_eq!(status.dma_heap_state, DeviceNodeState::Present);
        assert!(matches!(status.remoteproc, RemoteprocState::Running(_)));
        assert!(status.issues().is_empty());
        assert!(status.driver_and_skel_ready());
        assert!(!status.proven_usable);
        assert!(status.summary_line().contains("not yet proven usable"));

        let active_report = super::super::accel::AccelReport {
            state: super::super::accel::AccelState::Gpu,
            backend: Some("hexagon"),
            device: Some("Qualcomm Hexagon NPU".into()),
            evidence: Vec::new(),
            variant: None,
            pid: Some(42),
        };
        let active = status.with_active_accel(&active_report);
        assert!(active.proven_usable);
        assert!(active.summary_line().contains("active"));
        let json = active.to_json();
        assert_eq!(json["dsp_arch"], 73);
        assert_eq!(json["skel_available"], true);
        assert_eq!(json["proven_usable"], true);
    }

    #[test]
    fn hexagon_missing_nodes_and_stopped_remoteproc_report_fixes() {
        let (_root, dev, rproc, soc0) = make_hexagon_fixture();
        std::fs::write(soc0.join("family"), "Snapdragon\n").unwrap();
        std::fs::write(soc0.join("machine"), "X1P42100\n").unwrap();
        let rp = rproc.join("remoteproc0");
        std::fs::create_dir_all(&rp).unwrap();
        std::fs::write(rp.join("name"), "hexagon-cdsp\n").unwrap();
        std::fs::write(rp.join("state"), "offline\n").unwrap();

        let status = probe_hexagon_npu_at(&dev, &rproc, &soc0, false);
        assert!(status.detected);
        assert_eq!(status.fastrpc_state, DeviceNodeState::Missing);
        assert_eq!(status.dma_heap_state, DeviceNodeState::Missing);
        assert!(matches!(
            status.remoteproc,
            RemoteprocState::Stopped { ref state, .. } if state == "offline"
        ));
        let issues = status.issues();
        assert_eq!(issues.len(), 4);
        assert!(issues
            .iter()
            .any(|(r, f)| r.contains("/dev/fastrpc-cdsp") && f.is_some()));
        assert!(issues
            .iter()
            .any(|(r, f)| r.contains("/dev/dma_heap/system") && f.is_some()));
        assert!(issues
            .iter()
            .any(|(r, f)| r.contains("stopped") && f.is_some()));
        assert!(issues
            .iter()
            .any(|(r, f)| r.contains("libcdsprpc.so") && f.is_some()));
    }

    #[cfg(unix)]
    #[test]
    fn hexagon_permission_denied_devices_report_group_fix() {
        use std::os::unix::fs::PermissionsExt;

        let (_root, dev, rproc, soc0) = make_hexagon_fixture();
        std::fs::write(soc0.join("family"), "Snapdragon\n").unwrap();
        std::fs::write(soc0.join("machine"), "X1E80100\n").unwrap();
        let fastrpc = dev.join("fastrpc-cdsp");
        let dma = dev.join("dma_heap/system");
        std::fs::write(&fastrpc, b"").unwrap();
        std::fs::write(&dma, b"").unwrap();
        std::fs::set_permissions(&fastrpc, std::fs::Permissions::from_mode(0o000)).unwrap();
        std::fs::set_permissions(&dma, std::fs::Permissions::from_mode(0o000)).unwrap();

        let denied = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&fastrpc)
            .is_err();
        let status = probe_hexagon_npu_at(&dev, &rproc, &soc0, true);

        std::fs::set_permissions(&fastrpc, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::set_permissions(&dma, std::fs::Permissions::from_mode(0o600)).unwrap();

        if denied {
            assert_eq!(status.fastrpc_state, DeviceNodeState::PermissionDenied);
            assert_eq!(status.dma_heap_state, DeviceNodeState::PermissionDenied);
            let issues = status.issues();
            assert!(issues.iter().any(|(r, f)| {
                r.contains("not permitted")
                    && f.as_deref().is_some_and(|hint| hint.contains("group"))
            }));
        }
    }

    #[test]
    fn non_snapdragon_fixture_is_not_detected_as_hexagon() {
        let (_root, dev, rproc, soc0) = make_hexagon_fixture();
        std::fs::write(soc0.join("family"), "Intel\n").unwrap();
        std::fs::write(soc0.join("machine"), "MeteorLake\n").unwrap();
        let status = probe_hexagon_npu_at(&dev, &rproc, &soc0, false);
        assert!(!status.detected);
        assert_eq!(status.summary_line(), "not detected");
    }
}
