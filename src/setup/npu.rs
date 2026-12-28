//! NPU backend management for voxtype
//!
//! Manages Intel NPU acceleration via OpenVINO and reports Qualcomm Hexagon
//! CDSP NPU readiness for `transcribe.cpp` GGUF inference (`gguf_backend = "hexagon"`).
//! Unlike GPU (which switches binaries via symlinks), NPU is config-driven.

use crate::config::Config;
use std::path::Path;

const DEFAULT_OPENVINO_MODEL: &str = "base.en-int8";

/// Qualcomm Hexagon CDSP NPU hardware and access readiness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexagonNpuInfo {
    /// `/dev/fastrpc-cdsp` exists.
    pub fastrpc_present: bool,
    /// Current user has read+write access to `/dev/fastrpc-cdsp`.
    pub fastrpc_rw: bool,
    /// `/dev/dma_heap/system` exists (needed for unprivileged FastRPC DMA-BUF allocations).
    pub dma_heap_present: bool,
    /// Current user has read+write access to `/dev/dma_heap/system`.
    pub dma_heap_rw: bool,
    /// Matching `/sys/class/remoteproc/remoteproc*` directory name (e.g. `"remoteproc1"`).
    pub remoteproc: Option<String>,
    /// Remoteproc state (e.g. `"running"` or `"offline"`).
    pub remoteproc_state: Option<String>,
    /// Remoteproc firmware path (e.g. `"qcom/sm8550/ayntec/cdsp.mbn"`).
    pub remoteproc_firmware: Option<String>,
}

impl HexagonNpuInfo {
    /// True if any Qualcomm Hexagon CDSP hardware node was detected.
    pub fn detected(&self) -> bool {
        self.fastrpc_present || self.remoteproc.is_some()
    }

    /// True if CDSP remoteproc is running (or absent from sysfs while FastRPC is ready)
    /// and the current user can open both `/dev/fastrpc-cdsp` and `/dev/dma_heap/system`.
    pub fn ready(&self) -> bool {
        let rproc_ok = self
            .remoteproc_state
            .as_deref()
            .is_none_or(|state| state == "running");
        self.fastrpc_present
            && self.fastrpc_rw
            && self.dma_heap_present
            && self.dma_heap_rw
            && rproc_ok
    }

    /// Single-line summary for `voxtype info variants`.
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(rproc) = &self.remoteproc {
            let state = self.remoteproc_state.as_deref().unwrap_or("unknown");
            parts.push(format!("{rproc}: {state}"));
        }
        if self.fastrpc_present {
            parts.push(format!(
                "/dev/fastrpc-cdsp ({})",
                if self.fastrpc_rw {
                    "rw"
                } else {
                    "no rw access"
                }
            ));
        }
        if self.dma_heap_present {
            parts.push(format!(
                "/dev/dma_heap/system ({})",
                if self.dma_heap_rw {
                    "rw"
                } else {
                    "no rw access"
                }
            ));
        } else if self.fastrpc_present {
            parts.push("/dev/dma_heap/system (missing)".to_string());
        }
        format!("Qualcomm Hexagon CDSP ({})", parts.join(", "))
    }
}

fn path_is_rw(path: &Path) -> bool {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .is_ok()
}

/// Detect a Qualcomm Hexagon CDSP NPU using `/dev/fastrpc-cdsp`,
/// `/dev/dma_heap/system`, and `/sys/class/remoteproc/remoteproc*`.
pub fn detect_hexagon_npu() -> HexagonNpuInfo {
    detect_hexagon_npu_at(Path::new("/dev"), Path::new("/sys/class/remoteproc"))
}

pub(crate) fn detect_hexagon_npu_at(dev_dir: &Path, remoteproc_dir: &Path) -> HexagonNpuInfo {
    let fastrpc_path = dev_dir.join("fastrpc-cdsp");
    let fastrpc_present = fastrpc_path.exists();
    let fastrpc_rw = fastrpc_present && path_is_rw(&fastrpc_path);

    let dma_heap_path = dev_dir.join("dma_heap").join("system");
    let dma_heap_present = dma_heap_path.exists();
    let dma_heap_rw = dma_heap_present && path_is_rw(&dma_heap_path);

    let mut remoteproc = None;
    let mut remoteproc_state = None;
    let mut remoteproc_firmware = None;

    if let Ok(entries) = std::fs::read_dir(remoteproc_dir) {
        let mut dirs: Vec<_> = entries
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_str()
                    .is_some_and(|n| n.starts_with("remoteproc"))
            })
            .collect();
        dirs.sort_by_key(|e| e.file_name());
        for entry in dirs {
            let dir = entry.path();
            let name = std::fs::read_to_string(dir.join("name"))
                .ok()
                .map(|s| s.trim().to_string());
            let firmware = std::fs::read_to_string(dir.join("firmware"))
                .ok()
                .map(|s| s.trim().to_string());
            let is_cdsp = name
                .as_deref()
                .is_some_and(|n| n.to_ascii_lowercase().contains("cdsp"))
                || firmware
                    .as_deref()
                    .is_some_and(|f| f.to_ascii_lowercase().contains("cdsp"));
            if is_cdsp {
                remoteproc = entry.file_name().to_str().map(str::to_string);
                remoteproc_state = std::fs::read_to_string(dir.join("state"))
                    .ok()
                    .map(|s| s.trim().to_string());
                remoteproc_firmware = firmware;
                break;
            }
        }
    }

    HexagonNpuInfo {
        fastrpc_present,
        fastrpc_rw,
        dma_heap_present,
        dma_heap_rw,
        remoteproc,
        remoteproc_state,
        remoteproc_firmware,
    }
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
    let hexagon = detect_hexagon_npu();
    if detect_npu_hardware() {
        super::print_success("Intel NPU device detected (/dev/accel/)");
    } else if !hexagon.detected() {
        super::print_failure("No Intel NPU device found (/dev/accel/)");
    }

    if check_npu_driver() {
        super::print_success("intel_vpu kernel module loaded");
    } else if !hexagon.detected() {
        super::print_failure("intel_vpu kernel module not loaded");
        super::print_info("Install intel-npu-driver and reboot");
    }

    if hexagon.detected() {
        println!("\nQualcomm Hexagon CDSP (GGUF / transcribe.cpp):");
        if hexagon.fastrpc_present {
            if hexagon.fastrpc_rw {
                super::print_success("/dev/fastrpc-cdsp accessible (read/write)");
            } else {
                super::print_warning(
                    "/dev/fastrpc-cdsp present without user read/write access (check udev uaccess rule)",
                );
            }
        } else {
            super::print_failure("/dev/fastrpc-cdsp not found");
        }
        if hexagon.dma_heap_present {
            if hexagon.dma_heap_rw {
                super::print_success("/dev/dma_heap/system accessible (read/write)");
            } else {
                super::print_warning(
                    "/dev/dma_heap/system present without user read/write access (check udev uaccess rule)",
                );
            }
        } else {
            super::print_failure(
                "/dev/dma_heap/system not found (kernel needs CONFIG_DMABUF_HEAPS_SYSTEM=y)",
            );
        }
        if let Some(rproc) = &hexagon.remoteproc {
            let state = hexagon.remoteproc_state.as_deref().unwrap_or("unknown");
            let fw = hexagon
                .remoteproc_firmware
                .as_deref()
                .map(|f| format!(", firmware: {f}"))
                .unwrap_or_default();
            if state == "running" {
                super::print_success(&format!("CDSP remoteproc {rproc} is running{fw}"));
            } else {
                super::print_failure(&format!("CDSP remoteproc {rproc} state is '{state}'{fw}"));
            }
        }
        super::print_info(
            "Use with GGUF models via gguf_backend = \"hexagon\" (requires a worker built with GGML_HEXAGON=ON, libcdsprpc.so, and libggml-htp-*.so on ADSP_LIBRARY_PATH)",
        );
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

    #[test]
    fn test_detect_hexagon_npu_ready_from_sysfs_and_dev() {
        let tmp = tempfile::tempdir().unwrap();
        let dev = tmp.path().join("dev");
        let rproc = tmp.path().join("remoteproc");
        std::fs::create_dir_all(dev.join("dma_heap")).unwrap();
        std::fs::create_dir_all(rproc.join("remoteproc1")).unwrap();
        std::fs::write(dev.join("fastrpc-cdsp"), b"").unwrap();
        std::fs::write(dev.join("dma_heap/system"), b"").unwrap();
        std::fs::write(rproc.join("remoteproc1/name"), "30000000.remoteproc:cdsp\n").unwrap();
        std::fs::write(rproc.join("remoteproc1/state"), "running\n").unwrap();
        std::fs::write(
            rproc.join("remoteproc1/firmware"),
            "qcom/sm8550/ayntec/cdsp.mbn\n",
        )
        .unwrap();

        let info = detect_hexagon_npu_at(&dev, &rproc);
        assert!(info.detected());
        assert!(info.ready());
        assert_eq!(info.remoteproc.as_deref(), Some("remoteproc1"));
        assert_eq!(info.remoteproc_state.as_deref(), Some("running"));
        assert_eq!(
            info.remoteproc_firmware.as_deref(),
            Some("qcom/sm8550/ayntec/cdsp.mbn")
        );
        assert!(info.summary().contains("Qualcomm Hexagon CDSP"));
        assert!(info.summary().contains("remoteproc1: running"));
    }

    #[test]
    fn test_detect_hexagon_npu_missing_dma_heap_is_not_ready() {
        let tmp = tempfile::tempdir().unwrap();
        let dev = tmp.path().join("dev");
        let rproc = tmp.path().join("remoteproc");
        std::fs::create_dir_all(&dev).unwrap();
        std::fs::create_dir_all(rproc.join("remoteproc0")).unwrap();
        std::fs::write(dev.join("fastrpc-cdsp"), b"").unwrap();
        std::fs::write(rproc.join("remoteproc0/name"), "cdsp\n").unwrap();
        std::fs::write(rproc.join("remoteproc0/state"), "running\n").unwrap();

        let info = detect_hexagon_npu_at(&dev, &rproc);
        assert!(info.detected());
        assert!(!info.ready());
        assert!(!info.dma_heap_present);
        assert!(info.summary().contains("/dev/dma_heap/system (missing)"));
    }

    #[test]
    fn test_detect_hexagon_npu_absent_when_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let info = detect_hexagon_npu_at(&tmp.path().join("dev"), &tmp.path().join("remoteproc"));
        assert!(!info.detected());
        assert!(!info.ready());
    }
}
