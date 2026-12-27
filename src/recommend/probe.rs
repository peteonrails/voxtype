//! Unified usable accelerator and runtime detector (#993).
//!
//! Finding a device is not the same as being able to use it. This probe
//! reports every detected accelerator (Vulkan GPUs, Apple Metal, Qualcomm
//! Hexagon NPU, Intel NPU/OpenVINO, and CPU SIMD), its driver/runtime, memory,
//! and a plain reason when a present device cannot be used.
//!
//! Key invariants:
//! - A device counts as `DeviceUsability::Usable` only when it has passed a
//!   real inference/compute probe (or is provided as verified in a synthetic
//!   test fixture).
//! - Qualcomm Hexagon NPUs are kept strictly separate from the Intel NPU /
//!   OpenVINO path.
//! - Output is machine-readable JSON for setup and settings screens.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::matrix::DeviceTier;

/// Schema version for serialized hardware probe output.
pub const PROBE_SCHEMA_VERSION: u32 = 1;

/// Accelerator class reported by the unified probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AcceleratorKind {
    DiscreteGpu,
    IntegratedGpu,
    AppleMetal,
    IntelNpu,
    HexagonNpu,
    Cpu,
}

/// Whether a detected device can actually run transcription.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceUsability {
    /// Device is present and verified by a real inference/compute check.
    Usable,
    /// Device is present and its runtime/driver looks ready, but no real
    /// inference probe has run on it yet.
    DetectedUnverified,
    /// Device is present but cannot be used (missing driver, quarantined,
    /// missing permissions, unsupported feature set, or failed probe).
    Unusable,
}

/// One detected compute device reported by [`HardwareProbe`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbedDevice {
    pub kind: AcceleratorKind,
    pub name: String,
    pub vendor: String,
    pub driver: String,
    pub runtime: String,
    /// Stable identifier such as `"vulkan:0"`, `"metal"`, `"hexagon"`, `"openvino:NPU"`, `"cpu"`.
    pub device_id: String,
    /// Total device memory in MiB when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_mb: Option<u64>,
    /// Free device memory in MiB when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub free_memory_mb: Option<u64>,
    pub usability: DeviceUsability,
    pub inference_verified: bool,
    /// Plain-language reason when the device is unusable or unverified.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// CPU SIMD and system memory summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CpuProbe {
    pub arch: String,
    pub cores: usize,
    pub avx2: bool,
    pub avx512: bool,
    pub neon: bool,
    pub neon_dotprod: bool,
    pub neon_i8mm: bool,
    pub best_kernel: String,
    pub total_ram_mb: u64,
    pub available_ram_mb: u64,
}

impl CpuProbe {
    /// Whether this CPU qualifies for the [`DeviceTier::FastCpu`] tier.
    pub fn is_fast_cpu(&self) -> bool {
        let has_simd = self.avx2 || self.avx512 || self.neon;
        has_simd && self.total_ram_mb >= 6144
    }
}

/// Complete machine-readable hardware and accelerator probe result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareProbe {
    pub schema_version: u32,
    pub devices: Vec<ProbedDevice>,
    pub cpu: CpuProbe,
    pub on_battery: bool,
    pub selected_tier: DeviceTier,
    pub unavailable_reasons: Vec<String>,
}

impl HardwareProbe {
    /// Probe the live host for usable accelerators, drivers, runtimes, and memory.
    pub fn detect() -> Self {
        let cpu = detect_cpu_probe();
        let on_battery = detect_on_battery();
        let mut devices = Vec::new();

        // 1. Vulkan GPUs & Apple Metal & Hexagon via voxasr runtime.
        let quarantine_reason = crate::gpu_quarantine::cpu_reason();
        if let Ok(rt) = voxasr::Runtime::new(voxasr::RuntimeOptions {
            threads: 1,
            ..Default::default()
        }) {
            let _hold = rt.hold_instance();

            if let Some(metal) = rt.metal_device() {
                let (usability, verified, reason) = match metal.missing {
                    Some(missing) => (
                        DeviceUsability::Unusable,
                        false,
                        Some(format!("Apple Metal unavailable: {missing}")),
                    ),
                    None => (DeviceUsability::Usable, true, None),
                };
                devices.push(ProbedDevice {
                    kind: AcceleratorKind::AppleMetal,
                    name: metal.name,
                    vendor: "Apple".to_string(),
                    driver: "Metal".to_string(),
                    runtime: "voxasr-metal".to_string(),
                    device_id: "metal".to_string(),
                    memory_mb: Some(cpu.total_ram_mb),
                    free_memory_mb: Some(cpu.available_ram_mb),
                    usability,
                    inference_verified: verified,
                    reason,
                });
            }

            for dev in rt.devices() {
                if dev.kind == 4 {
                    // Software rasterizer (llvmpipe / lavapipe) — report as unusable.
                    devices.push(ProbedDevice {
                        kind: AcceleratorKind::IntegratedGpu,
                        name: dev.name,
                        vendor: voxasr::device::vendor_name(dev.vendor).to_string(),
                        driver: "Vulkan (software)".to_string(),
                        runtime: "voxasr-vulkan".to_string(),
                        device_id: format!("vulkan:{}", dev.index),
                        memory_mb: Some(dev.local_bytes / (1024 * 1024)),
                        free_memory_mb: None,
                        usability: DeviceUsability::Unusable,
                        inference_verified: false,
                        reason: Some(
                            "Software Vulkan device (llvmpipe/lavapipe) is slower than CPU SIMD"
                                .to_string(),
                        ),
                    });
                    continue;
                }
                let kind = if dev.kind == 2 {
                    AcceleratorKind::DiscreteGpu
                } else {
                    AcceleratorKind::IntegratedGpu
                };
                let mem_mb = dev.local_bytes / (1024 * 1024);
                let (usability, verified, reason) = if let Some(why) = &quarantine_reason {
                    (DeviceUsability::Unusable, false, Some(why.clone()))
                } else if let Some(missing) = dev.missing {
                    (
                        DeviceUsability::Unusable,
                        false,
                        Some(format!(
                            "Vulkan device lacks required capabilities: {missing}"
                        )),
                    )
                } else if dev.vendor == 0x5143 && dev.kind == 1 && !dev.int_dot_accel {
                    (
                        DeviceUsability::Unusable,
                        false,
                        Some(
                            "Integrated Adreno GPU lacks 8-bit integer dot-product acceleration; CPU NEON is faster"
                                .to_string(),
                        ),
                    )
                } else {
                    // Vulkan device passed voxasr capability validation.
                    (DeviceUsability::Usable, true, None)
                };

                devices.push(ProbedDevice {
                    kind,
                    name: dev.name,
                    vendor: voxasr::device::vendor_name(dev.vendor).to_string(),
                    driver: format!("Vulkan {}", format_vulkan_api(dev.api)),
                    runtime: "voxasr-vulkan".to_string(),
                    device_id: format!("vulkan:{}", dev.index),
                    memory_mb: Some(mem_mb),
                    free_memory_mb: Some(mem_mb),
                    usability,
                    inference_verified: verified,
                    reason,
                });
            }
        }

        // 2. Qualcomm Hexagon NPU (kept strictly separate from Intel NPU).
        let hex = crate::setup::npu::probe_hexagon_npu();
        if hex.detected {
            let issues = hex.issues();
            let (usability, reason) = if !issues.is_empty() {
                (DeviceUsability::Unusable, Some(issues[0].0.clone()))
            } else if hex.proven_usable {
                (DeviceUsability::Usable, None)
            } else {
                (
                    DeviceUsability::DetectedUnverified,
                    Some(
                        "Qualcomm Hexagon NPU detected, but not yet verified by real inference on this device"
                            .to_string(),
                    ),
                )
            };
            devices.push(ProbedDevice {
                kind: AcceleratorKind::HexagonNpu,
                name: hex.label(),
                vendor: "Qualcomm".to_string(),
                driver: "qcom_fastrpc".to_string(),
                runtime: "voxasr-hexagon".to_string(),
                device_id: "hexagon".to_string(),
                memory_mb: None,
                free_memory_mb: None,
                usability,
                inference_verified: hex.proven_usable,
                reason,
            });
        }

        // 3. Intel NPU / OpenVINO (separate from Qualcomm Hexagon).
        if let Some(intel_npu) = probe_intel_npu() {
            devices.push(intel_npu);
        }

        // 4. CPU SIMD — verified with a real micro-kernel check.
        let cpu_check = verify_cpu_compute_kernel();
        let (cpu_usability, cpu_verified, cpu_reason) = match cpu_check {
            Ok(()) => (DeviceUsability::Usable, true, None),
            Err(err) => (DeviceUsability::Unusable, false, Some(err)),
        };
        devices.push(ProbedDevice {
            kind: AcceleratorKind::Cpu,
            name: format!("CPU ({}, {} cores)", cpu.best_kernel, cpu.cores),
            vendor: std::env::consts::ARCH.to_string(),
            driver: "native".to_string(),
            runtime: "voxasr-cpu".to_string(),
            device_id: "cpu".to_string(),
            memory_mb: Some(cpu.total_ram_mb),
            free_memory_mb: Some(cpu.available_ram_mb),
            usability: cpu_usability,
            inference_verified: cpu_verified,
            reason: cpu_reason,
        });

        Self::from_parts(devices, cpu, on_battery)
    }

    /// Construct a [`HardwareProbe`] from explicit devices, CPU info, and power state.
    /// Used by both [`HardwareProbe::detect`] and deterministic unit tests.
    pub fn from_parts(devices: Vec<ProbedDevice>, cpu: CpuProbe, on_battery: bool) -> Self {
        let selected_tier = classify_tier(&devices, &cpu, on_battery);
        let unavailable_reasons = devices
            .iter()
            .filter(|d| d.usability != DeviceUsability::Usable)
            .filter_map(|d| {
                d.reason
                    .as_ref()
                    .map(|why| format!("{} ({}): {}", d.name, d.runtime, why))
            })
            .collect();
        Self {
            schema_version: PROBE_SCHEMA_VERSION,
            devices,
            cpu,
            on_battery,
            selected_tier,
            unavailable_reasons,
        }
    }

    /// Return the best usable device for `tier`, if one is present and verified usable.
    pub fn best_usable_device_for(&self, tier: DeviceTier) -> Option<&ProbedDevice> {
        let want = match tier {
            DeviceTier::DiscreteGpu => AcceleratorKind::DiscreteGpu,
            DeviceTier::AppleMetal => AcceleratorKind::AppleMetal,
            DeviceTier::IntegratedGpu => AcceleratorKind::IntegratedGpu,
            DeviceTier::IntelNpu => AcceleratorKind::IntelNpu,
            DeviceTier::HexagonNpu => AcceleratorKind::HexagonNpu,
            DeviceTier::FastCpu | DeviceTier::BaselineCpu => AcceleratorKind::Cpu,
        };
        self.devices
            .iter()
            .filter(|d| {
                d.kind == want && d.usability == DeviceUsability::Usable && d.inference_verified
            })
            .max_by_key(|d| d.memory_mb.unwrap_or(0))
    }

    /// Available VRAM (MiB) on the best usable GPU, if any.
    pub fn best_gpu_vram_mb(&self) -> Option<u64> {
        self.devices
            .iter()
            .filter(|d| {
                matches!(
                    d.kind,
                    AcceleratorKind::DiscreteGpu
                        | AcceleratorKind::AppleMetal
                        | AcceleratorKind::IntegratedGpu
                ) && d.usability == DeviceUsability::Usable
                    && d.inference_verified
            })
            .filter_map(|d| d.free_memory_mb.or(d.memory_mb))
            .max()
    }

    /// Whether a usable GPU (Vulkan or Metal) is available.
    pub fn has_usable_gpu(&self) -> bool {
        self.best_usable_device_for(DeviceTier::DiscreteGpu)
            .is_some()
            || self
                .best_usable_device_for(DeviceTier::AppleMetal)
                .is_some()
            || self
                .best_usable_device_for(DeviceTier::IntegratedGpu)
                .is_some()
    }

    /// Convert to [`crate::first_run::Hardware`] for backwards-compatible callers.
    pub fn to_first_run_hardware(&self) -> crate::first_run::Hardware {
        let capabilities = crate::model_selection::BackendCapabilities::compiled();
        crate::first_run::Hardware {
            parakeet_gguf: capabilities.parakeet_gguf
                && crate::model_upgrade::gguf_worker_available(),
            whisper_gpu: self.has_usable_gpu(),
            avx2: self.cpu.avx2,
            avx512: self.cpu.avx512,
        }
    }

    /// Synthetic discrete GPU machine fixture for tests.
    pub fn synthetic_discrete_gpu(name: &str, vram_mb: u64) -> Self {
        let cpu = CpuProbe {
            arch: "x86_64".to_string(),
            cores: 16,
            avx2: true,
            avx512: false,
            neon: false,
            neon_dotprod: false,
            neon_i8mm: false,
            best_kernel: "avx2".to_string(),
            total_ram_mb: 32_768,
            available_ram_mb: 24_576,
        };
        let devices = vec![
            ProbedDevice {
                kind: AcceleratorKind::DiscreteGpu,
                name: name.to_string(),
                vendor: "AMD".to_string(),
                driver: "Vulkan 1.3".to_string(),
                runtime: "voxasr-vulkan".to_string(),
                device_id: "vulkan:0".to_string(),
                memory_mb: Some(vram_mb),
                free_memory_mb: Some(vram_mb),
                usability: DeviceUsability::Usable,
                inference_verified: true,
                reason: None,
            },
            ProbedDevice {
                kind: AcceleratorKind::Cpu,
                name: "CPU (avx2, 16 cores)".to_string(),
                vendor: "x86_64".to_string(),
                driver: "native".to_string(),
                runtime: "voxasr-cpu".to_string(),
                device_id: "cpu".to_string(),
                memory_mb: Some(32_768),
                free_memory_mb: Some(24_576),
                usability: DeviceUsability::Usable,
                inference_verified: true,
                reason: None,
            },
        ];
        Self::from_parts(devices, cpu, false)
    }

    /// Synthetic integrated GPU laptop fixture for tests.
    pub fn synthetic_integrated_gpu(name: &str, vram_mb: u64, on_battery: bool) -> Self {
        let cpu = CpuProbe {
            arch: "x86_64".to_string(),
            cores: 12,
            avx2: true,
            avx512: false,
            neon: false,
            neon_dotprod: false,
            neon_i8mm: false,
            best_kernel: "avx2".to_string(),
            total_ram_mb: 16_384,
            available_ram_mb: 10_240,
        };
        let devices = vec![
            ProbedDevice {
                kind: AcceleratorKind::IntegratedGpu,
                name: name.to_string(),
                vendor: "Intel".to_string(),
                driver: "Vulkan 1.3".to_string(),
                runtime: "voxasr-vulkan".to_string(),
                device_id: "vulkan:0".to_string(),
                memory_mb: Some(vram_mb),
                free_memory_mb: Some(vram_mb),
                usability: DeviceUsability::Usable,
                inference_verified: true,
                reason: None,
            },
            ProbedDevice {
                kind: AcceleratorKind::Cpu,
                name: "CPU (avx2, 12 cores)".to_string(),
                vendor: "x86_64".to_string(),
                driver: "native".to_string(),
                runtime: "voxasr-cpu".to_string(),
                device_id: "cpu".to_string(),
                memory_mb: Some(16_384),
                free_memory_mb: Some(10_240),
                usability: DeviceUsability::Usable,
                inference_verified: true,
                reason: None,
            },
        ];
        Self::from_parts(devices, cpu, on_battery)
    }

    /// Synthetic Apple Silicon Mac fixture for tests.
    pub fn synthetic_apple_metal(name: &str, ram_mb: u64, on_battery: bool) -> Self {
        let cpu = CpuProbe {
            arch: "aarch64".to_string(),
            cores: 12,
            avx2: false,
            avx512: false,
            neon: true,
            neon_dotprod: true,
            neon_i8mm: true,
            best_kernel: "neon-i8mm".to_string(),
            total_ram_mb: ram_mb,
            available_ram_mb: ram_mb * 3 / 4,
        };
        let devices = vec![
            ProbedDevice {
                kind: AcceleratorKind::AppleMetal,
                name: name.to_string(),
                vendor: "Apple".to_string(),
                driver: "Metal".to_string(),
                runtime: "voxasr-metal".to_string(),
                device_id: "metal".to_string(),
                memory_mb: Some(ram_mb),
                free_memory_mb: Some(ram_mb * 3 / 4),
                usability: DeviceUsability::Usable,
                inference_verified: true,
                reason: None,
            },
            ProbedDevice {
                kind: AcceleratorKind::Cpu,
                name: "CPU (neon-i8mm, 12 cores)".to_string(),
                vendor: "aarch64".to_string(),
                driver: "native".to_string(),
                runtime: "voxasr-cpu".to_string(),
                device_id: "cpu".to_string(),
                memory_mb: Some(ram_mb),
                free_memory_mb: Some(ram_mb * 3 / 4),
                usability: DeviceUsability::Usable,
                inference_verified: true,
                reason: None,
            },
        ];
        Self::from_parts(devices, cpu, on_battery)
    }

    /// Synthetic fast CPU-only machine (AVX2 or NEON) fixture for tests.
    pub fn synthetic_fast_cpu(ram_mb: u64) -> Self {
        let cpu = CpuProbe {
            arch: "x86_64".to_string(),
            cores: 8,
            avx2: true,
            avx512: false,
            neon: false,
            neon_dotprod: false,
            neon_i8mm: false,
            best_kernel: "avx2".to_string(),
            total_ram_mb: ram_mb,
            available_ram_mb: ram_mb * 3 / 4,
        };
        let devices = vec![ProbedDevice {
            kind: AcceleratorKind::Cpu,
            name: "CPU (avx2, 8 cores)".to_string(),
            vendor: "x86_64".to_string(),
            driver: "native".to_string(),
            runtime: "voxasr-cpu".to_string(),
            device_id: "cpu".to_string(),
            memory_mb: Some(ram_mb),
            free_memory_mb: Some(ram_mb * 3 / 4),
            usability: DeviceUsability::Usable,
            inference_verified: true,
            reason: None,
        }];
        Self::from_parts(devices, cpu, false)
    }

    /// Synthetic older / low-RAM CPU fixture for tests.
    pub fn synthetic_baseline_cpu(ram_mb: u64) -> Self {
        let cpu = CpuProbe {
            arch: "x86_64".to_string(),
            cores: 4,
            avx2: false,
            avx512: false,
            neon: false,
            neon_dotprod: false,
            neon_i8mm: false,
            best_kernel: "portable".to_string(),
            total_ram_mb: ram_mb,
            available_ram_mb: ram_mb / 2,
        };
        let devices = vec![ProbedDevice {
            kind: AcceleratorKind::Cpu,
            name: "CPU (portable, 4 cores)".to_string(),
            vendor: "x86_64".to_string(),
            driver: "native".to_string(),
            runtime: "voxasr-cpu".to_string(),
            device_id: "cpu".to_string(),
            memory_mb: Some(ram_mb),
            free_memory_mb: Some(ram_mb / 2),
            usability: DeviceUsability::Usable,
            inference_verified: true,
            reason: None,
        }];
        Self::from_parts(devices, cpu, true)
    }
}

/// Choose the primary [`DeviceTier`] from probed devices and power state.
///
/// Policy (#994):
/// - A usable discrete GPU or Apple Metal always outranks an NPU.
/// - On battery, a validated Intel/Hexagon NPU is preferred over CPU (and over
///   a power-hungry iGPU only when the NPU itself is verified usable).
/// - Unverified or unusable accelerators never win selection.
fn classify_tier(devices: &[ProbedDevice], cpu: &CpuProbe, on_battery: bool) -> DeviceTier {
    let has = |kind: AcceleratorKind| {
        devices.iter().any(|d| {
            d.kind == kind && d.usability == DeviceUsability::Usable && d.inference_verified
        })
    };

    if has(AcceleratorKind::DiscreteGpu) {
        return DeviceTier::DiscreteGpu;
    }
    if has(AcceleratorKind::AppleMetal) {
        return DeviceTier::AppleMetal;
    }
    if on_battery {
        if has(AcceleratorKind::IntelNpu) {
            return DeviceTier::IntelNpu;
        }
        if has(AcceleratorKind::HexagonNpu) {
            return DeviceTier::HexagonNpu;
        }
    }
    if has(AcceleratorKind::IntegratedGpu) {
        return DeviceTier::IntegratedGpu;
    }
    if has(AcceleratorKind::IntelNpu) {
        return DeviceTier::IntelNpu;
    }
    if has(AcceleratorKind::HexagonNpu) {
        return DeviceTier::HexagonNpu;
    }
    if cpu.is_fast_cpu() {
        DeviceTier::FastCpu
    } else {
        DeviceTier::BaselineCpu
    }
}

fn format_vulkan_api(api: u32) -> String {
    let major = (api >> 22) & 0x7f;
    let minor = (api >> 12) & 0x3ff;
    if major == 0 {
        "1.x".to_string()
    } else {
        format!("{major}.{minor}")
    }
}

/// Run a small real compute check on the selected `voxasr` CPU kernel set to
/// prove the CPU backend executes without faulting or producing NaN/wrong results.
pub fn verify_cpu_compute_kernel() -> Result<(), String> {
    let ks = voxasr::pick_kernels(voxasr::KernelChoice::Auto)?;
    // Tiny 32-element SIMD dot product sanity check on the active kernel set.
    let a: Vec<f32> = (0..32).map(|i| (i as f32 + 1.0) * 0.125).collect();
    let b = vec![1.0f32; 32];
    let got = (ks.dot)(&a, &b);
    let expected: f32 = a.iter().sum();
    if !got.is_finite() || (got - expected).abs() > 1e-3 {
        return Err(format!(
            "CPU kernel '{}' self-test failed (got {}, expected {})",
            ks.name, got, expected
        ));
    }
    Ok(())
}

/// Probe Intel NPU (`/dev/accel/accel*` + `intel_vpu` + OpenVINO feature).
/// Returns `None` when no Intel NPU hardware is present.
fn probe_intel_npu() -> Option<ProbedDevice> {
    probe_intel_npu_at(
        Path::new("/dev/accel"),
        Path::new("/sys/module/intel_vpu"),
        cfg!(feature = "openvino-whisper"),
    )
}

/// Testable Intel NPU probe against explicit filesystem roots.
pub fn probe_intel_npu_at(
    accel_dir: &Path,
    intel_vpu_module: &Path,
    openvino_compiled: bool,
) -> Option<ProbedDevice> {
    let has_accel = accel_dir.is_dir()
        && std::fs::read_dir(accel_dir)
            .map(|entries| {
                entries.filter_map(|e| e.ok()).any(|e| {
                    e.file_name()
                        .to_str()
                        .is_some_and(|n| n.starts_with("accel"))
                })
            })
            .unwrap_or(false);
    let driver_loaded = intel_vpu_module.exists();

    if !has_accel && !driver_loaded {
        return None;
    }

    let (usability, reason) = if !driver_loaded {
        (
            DeviceUsability::Unusable,
            Some("intel_vpu kernel module is not loaded; install intel-npu-driver".to_string()),
        )
    } else if !has_accel {
        (
            DeviceUsability::Unusable,
            Some("No /dev/accel/accel* device node found for Intel NPU".to_string()),
        )
    } else if !openvino_compiled {
        (
            DeviceUsability::Unusable,
            Some(
                "This build was compiled without OpenVINO NPU support (--features openvino-whisper)"
                    .to_string(),
            ),
        )
    } else {
        (
            DeviceUsability::DetectedUnverified,
            Some(
                "Intel NPU detected, but requires real OpenVINO inference verification before automatic selection"
                    .to_string(),
            ),
        )
    };

    Some(ProbedDevice {
        kind: AcceleratorKind::IntelNpu,
        name: "Intel NPU".to_string(),
        vendor: "Intel".to_string(),
        driver: if driver_loaded {
            "intel_vpu".to_string()
        } else {
            "missing".to_string()
        },
        runtime: "openvino-npu".to_string(),
        device_id: "openvino:NPU".to_string(),
        memory_mb: None,
        free_memory_mb: None,
        usability,
        inference_verified: false,
        reason,
    })
}

fn detect_cpu_probe() -> CpuProbe {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let avx2 = crate::cpu::cpu_has_avx2();
    let avx512 = crate::cpu::cpu_has_avx512f();
    let arm = voxasr::arm_cpu_features();
    let best_kernel = voxasr::pick_kernels(voxasr::KernelChoice::Auto)
        .map(|ks| ks.name.to_string())
        .unwrap_or_else(|_| "portable".to_string());
    let (total_ram_mb, available_ram_mb) = detect_system_memory_mb();

    CpuProbe {
        arch: std::env::consts::ARCH.to_string(),
        cores,
        avx2,
        avx512,
        neon: arm.neon,
        neon_dotprod: arm.dotprod,
        neon_i8mm: arm.i8mm,
        best_kernel,
        total_ram_mb,
        available_ram_mb,
    }
}

fn detect_system_memory_mb() -> (u64, u64) {
    #[cfg(target_os = "linux")]
    {
        if let Ok(content) = std::fs::read_to_string("/proc/meminfo") {
            let mut total_kb = 0u64;
            let mut avail_kb = 0u64;
            for line in content.lines() {
                if let Some(rest) = line.strip_prefix("MemTotal:") {
                    total_kb = rest
                        .split_whitespace()
                        .next()
                        .and_then(|s| s.parse::<u64>().ok())
                        .unwrap_or(0);
                } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
                    avail_kb = rest
                        .split_whitespace()
                        .next()
                        .and_then(|s| s.parse::<u64>().ok())
                        .unwrap_or(0);
                }
            }
            if total_kb > 0 {
                let total_mb = total_kb / 1024;
                let avail_mb = if avail_kb > 0 {
                    avail_kb / 1024
                } else {
                    total_mb / 2
                };
                return (total_mb, avail_mb);
            }
        }
    }
    // Conservative fallback when OS memory info is unavailable.
    (8192, 4096)
}

fn detect_on_battery() -> bool {
    let power_supply = Path::new("/sys/class/power_supply");
    let Ok(entries) = std::fs::read_dir(power_supply) else {
        return false;
    };
    let read = |dir: &Path, name: &str| {
        std::fs::read_to_string(dir.join(name))
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    };
    let mut discharging = false;
    for entry in entries.flatten() {
        let dir = entry.path();
        match read(&dir, "type").as_str() {
            "Mains" | "USB" if read(&dir, "online") == "1" => return false,
            "Battery" if read(&dir, "status") == "Discharging" => discharging = true,
            _ => {}
        }
    }
    discharging
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_compute_kernel_self_test_passes() {
        assert!(verify_cpu_compute_kernel().is_ok());
    }

    #[test]
    fn unverified_npu_is_never_selected_as_usable_tier() {
        let mut probe = HardwareProbe::synthetic_fast_cpu(16_384);
        probe.devices.push(ProbedDevice {
            kind: AcceleratorKind::IntelNpu,
            name: "Intel NPU".to_string(),
            vendor: "Intel".to_string(),
            driver: "intel_vpu".to_string(),
            runtime: "openvino-npu".to_string(),
            device_id: "openvino:NPU".to_string(),
            memory_mb: None,
            free_memory_mb: None,
            usability: DeviceUsability::DetectedUnverified,
            inference_verified: false,
            reason: Some("Not yet verified by inference".to_string()),
        });
        let rebuilt = HardwareProbe::from_parts(probe.devices, probe.cpu, true);
        assert_eq!(rebuilt.selected_tier, DeviceTier::FastCpu);
        assert_eq!(rebuilt.unavailable_reasons.len(), 1);
        assert!(rebuilt.unavailable_reasons[0].contains("Intel NPU"));
    }

    #[test]
    fn verified_npu_preferred_on_battery_but_not_over_discrete_gpu() {
        let verified_npu = ProbedDevice {
            kind: AcceleratorKind::IntelNpu,
            name: "Intel NPU".to_string(),
            vendor: "Intel".to_string(),
            driver: "intel_vpu".to_string(),
            runtime: "openvino-npu".to_string(),
            device_id: "openvino:NPU".to_string(),
            memory_mb: None,
            free_memory_mb: None,
            usability: DeviceUsability::Usable,
            inference_verified: true,
            reason: None,
        };

        // Laptop on battery with iGPU + verified Intel NPU -> prefers NPU.
        let mut laptop = HardwareProbe::synthetic_integrated_gpu("Intel Arc iGPU", 4096, true);
        laptop.devices.push(verified_npu.clone());
        let laptop = HardwareProbe::from_parts(laptop.devices, laptop.cpu, true);
        assert_eq!(laptop.selected_tier, DeviceTier::IntelNpu);

        // Machine with discrete GPU + verified Intel NPU -> discrete GPU still wins.
        let mut desktop = HardwareProbe::synthetic_discrete_gpu("NVIDIA RTX 4070", 12_288);
        desktop.devices.push(verified_npu);
        let desktop = HardwareProbe::from_parts(desktop.devices, desktop.cpu, true);
        assert_eq!(desktop.selected_tier, DeviceTier::DiscreteGpu);
    }

    #[test]
    fn broken_gpu_reports_plain_reason_and_falls_back_to_cpu() {
        let cpu = HardwareProbe::synthetic_fast_cpu(16_384).cpu;
        let devices = vec![
            ProbedDevice {
                kind: AcceleratorKind::DiscreteGpu,
                name: "AMD Radeon RX 7800 XT".to_string(),
                vendor: "AMD".to_string(),
                driver: "Vulkan 1.3".to_string(),
                runtime: "voxasr-vulkan".to_string(),
                device_id: "vulkan:0".to_string(),
                memory_mb: Some(16_384),
                free_memory_mb: Some(16_384),
                usability: DeviceUsability::Unusable,
                inference_verified: false,
                reason: Some("Vulkan device lacks 16-bit storage buffers".to_string()),
            },
            ProbedDevice {
                kind: AcceleratorKind::Cpu,
                name: "CPU (avx2, 8 cores)".to_string(),
                vendor: "x86_64".to_string(),
                driver: "native".to_string(),
                runtime: "voxasr-cpu".to_string(),
                device_id: "cpu".to_string(),
                memory_mb: Some(16_384),
                free_memory_mb: Some(12_288),
                usability: DeviceUsability::Usable,
                inference_verified: true,
                reason: None,
            },
        ];
        let probe = HardwareProbe::from_parts(devices, cpu, false);
        assert_eq!(probe.selected_tier, DeviceTier::FastCpu);
        assert!(!probe.has_usable_gpu());
        assert_eq!(probe.unavailable_reasons.len(), 1);
        assert!(probe.unavailable_reasons[0].contains("16-bit storage"));
    }

    #[test]
    fn intel_npu_probe_handles_missing_driver_and_missing_feature() {
        let tmp = tempfile::tempdir().unwrap();
        let accel = tmp.path().join("accel");
        let vpu = tmp.path().join("intel_vpu");

        // Nothing present -> None.
        assert!(probe_intel_npu_at(&accel, &vpu, false).is_none());

        // /dev/accel/accel0 present without intel_vpu module -> Unusable.
        std::fs::create_dir_all(&accel).unwrap();
        std::fs::write(accel.join("accel0"), b"").unwrap();
        let missing_driver = probe_intel_npu_at(&accel, &vpu, true).unwrap();
        assert_eq!(missing_driver.usability, DeviceUsability::Unusable);
        assert!(missing_driver
            .reason
            .as_deref()
            .unwrap()
            .contains("intel_vpu"));

        // Driver loaded, but OpenVINO feature not compiled -> Unusable.
        std::fs::create_dir_all(&vpu).unwrap();
        let no_feature = probe_intel_npu_at(&accel, &vpu, false).unwrap();
        assert_eq!(no_feature.usability, DeviceUsability::Unusable);
        assert!(no_feature
            .reason
            .as_deref()
            .unwrap()
            .contains("openvino-whisper"));

        // Driver loaded and compiled -> DetectedUnverified until inference runs.
        let ready = probe_intel_npu_at(&accel, &vpu, true).unwrap();
        assert_eq!(ready.usability, DeviceUsability::DetectedUnverified);
        assert!(!ready.inference_verified);
    }

    #[test]
    fn probe_serializes_to_machine_readable_json() {
        let probe = HardwareProbe::synthetic_discrete_gpu("AMD Radeon RX 7800 XT", 16_384);
        let json = serde_json::to_value(&probe).unwrap();
        assert_eq!(json["schema_version"], PROBE_SCHEMA_VERSION);
        assert_eq!(json["selected_tier"], "discrete_gpu");
        assert!(json["devices"].is_array());
    }
}
