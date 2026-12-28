//! Parakeet/ONNX backend management.
//!
//! User-facing wrapper around [`super::binary`] for the legacy
//! `voxtype setup onnx`/`voxtype setup parakeet` CLI.

use super::binary::{self, EngineFamily, Variant};
use std::path::Path;

/// Parakeet backend variants exposed to existing callers (status formatting,
/// CLI dispatch). Each maps to one [`Variant`] in the `Onnx` family.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParakeetBackend {
    Avx2,
    Avx512,
    /// CUDA 12.x (NVIDIA, ort built against libcudart.so.12)
    Cuda12,
    /// CUDA 13.x (NVIDIA, ort built against libcudart.so.13, requires driver 580+)
    Cuda13,
    /// Unversioned CUDA binary (source-built or pre-0.7.0).
    Cuda,
    Migraphx,
    /// Custom binary (source-compiled without specific suffix)
    Custom,
}

impl ParakeetBackend {
    fn variant(self) -> Variant {
        match self {
            ParakeetBackend::Avx2 => Variant::OnnxAvx2,
            ParakeetBackend::Avx512 => Variant::OnnxAvx512,
            ParakeetBackend::Cuda12 => Variant::OnnxCuda12,
            ParakeetBackend::Cuda13 => Variant::OnnxCuda13,
            ParakeetBackend::Cuda => Variant::OnnxCuda,
            ParakeetBackend::Migraphx => Variant::OnnxMigraphx,
            ParakeetBackend::Custom => Variant::OnnxNative,
        }
    }

    fn from_variant(v: Variant) -> Option<Self> {
        match v {
            Variant::OnnxAvx2 => Some(ParakeetBackend::Avx2),
            Variant::OnnxAvx512 => Some(ParakeetBackend::Avx512),
            Variant::OnnxCuda12 => Some(ParakeetBackend::Cuda12),
            Variant::OnnxCuda13 => Some(ParakeetBackend::Cuda13),
            Variant::OnnxCuda => Some(ParakeetBackend::Cuda),
            Variant::OnnxMigraphx => Some(ParakeetBackend::Migraphx),
            Variant::OnnxNative => Some(ParakeetBackend::Custom),
            _ => None,
        }
    }

    pub fn display_name(&self) -> &'static str {
        self.variant().display()
    }

    fn whisper_equivalent(&self) -> Variant {
        match self {
            ParakeetBackend::Avx2 => Variant::WhisperAvx2,
            ParakeetBackend::Avx512 => Variant::WhisperAvx512,
            // GPU users get Vulkan as the closest Whisper equivalent.
            ParakeetBackend::Cuda12
            | ParakeetBackend::Cuda13
            | ParakeetBackend::Cuda
            | ParakeetBackend::Migraphx => Variant::WhisperVulkan,
            ParakeetBackend::Custom => Variant::WhisperNative,
        }
    }
}

/// True if the active variant is in the ONNX family.
pub fn is_parakeet_active() -> bool {
    binary::active_variant()
        .map(|v| v.family() == EngineFamily::Onnx)
        .unwrap_or(false)
}

pub fn detect_current_parakeet_backend() -> Option<ParakeetBackend> {
    ParakeetBackend::from_variant(binary::active_variant()?)
}

pub fn detect_available_backends() -> Vec<ParakeetBackend> {
    binary::enumerate_installed()
        .into_iter()
        .filter_map(ParakeetBackend::from_variant)
        .collect()
}

/// Detect which Whisper backend is currently active (legacy helper retained
/// for `show_status` output).
fn detect_current_whisper_variant() -> Option<Variant> {
    binary::active_variant().filter(|v| v.family() == EngineFamily::Whisper)
}

/// Pick the best ONNX variant for this system.
fn detect_best_parakeet_backend() -> Option<ParakeetBackend> {
    // Read the package layout directly rather than `binary::inventory()`,
    // which lists no variants when this command runs from outside it (the
    // `/usr/local/bin` wrapper case) even though the switch targets it.
    let statuses = binary::variant_statuses(
        Path::new(binary::LIB_DIR),
        &binary::detect_cpu(),
        &binary::detect_gpus(),
        binary::active_variant(),
    );
    pick_best_backend(&statuses, detect_cuda_runtime_major())
}

fn pick_best_backend(
    statuses: &[binary::VariantStatus],
    host_cuda: Option<i32>,
) -> Option<ParakeetBackend> {
    let installed_onnx: Vec<&binary::VariantStatus> = statuses
        .iter()
        .filter(|s| s.installed && s.variant.family() == EngineFamily::Onnx)
        .collect();

    if installed_onnx.is_empty() {
        return None;
    }

    // Prefer CUDA on NVIDIA hosts. cu12 vs cu13 binaries differ only in which
    // ONNX Runtime prebuilt they bundle (libcudart.so.12 vs .13); pick the one
    // matching the host's runtime so the EP doesn't fail to register and
    // silently fall back to CPU.
    let cuda_pref: &[Variant] = match host_cuda {
        Some(13) => &[Variant::OnnxCuda13, Variant::OnnxCuda, Variant::OnnxCuda12],
        Some(12) => &[Variant::OnnxCuda12, Variant::OnnxCuda, Variant::OnnxCuda13],
        // Host CUDA detection failed; prefer cu13 since CUDA 13 is the
        // rolling-distro default. Users on cu12 can override manually.
        _ => &[Variant::OnnxCuda13, Variant::OnnxCuda12, Variant::OnnxCuda],
    };
    for v in cuda_pref {
        if let Some(status) = installed_onnx.iter().find(|s| &s.variant == v) {
            if status.runs_on_this_cpu && status.gpu_available {
                return ParakeetBackend::from_variant(*v);
            }
        }
    }

    // Then MIGraphX, then CPU-only backends.
    let preference = [
        Variant::OnnxMigraphx,
        Variant::OnnxAvx512,
        Variant::OnnxAvx2,
        Variant::OnnxNative,
    ];
    for v in preference {
        if let Some(status) = installed_onnx.iter().find(|s| s.variant == v) {
            if status.runs_on_this_cpu && status.gpu_available {
                return ParakeetBackend::from_variant(v);
            }
        }
    }
    // Fall back to whatever's installed even if the heuristic warns against it.
    installed_onnx
        .first()
        .and_then(|s| ParakeetBackend::from_variant(s.variant))
}

/// Detect the host's CUDA runtime major version by dlopen'ing libcudart.
/// Returns Some(12), Some(13), or None if CUDA isn't installed or the probe
/// fails. Used by detect_best_parakeet_backend to pick between voxtype-onnx-cuda-12
/// and voxtype-onnx-cuda-13 based on what the host can actually run.
pub fn detect_cuda_runtime_major() -> Option<i32> {
    use std::ffi::CString;
    let candidates = ["libcudart.so", "libcudart.so.13", "libcudart.so.12"];
    let handle = candidates.iter().find_map(|name| {
        let cstr = CString::new(*name).ok()?;
        let h = unsafe { libc::dlopen(cstr.as_ptr(), libc::RTLD_LAZY) };
        if h.is_null() {
            None
        } else {
            Some(h)
        }
    })?;

    let sym_name = CString::new("cudaRuntimeGetVersion").ok()?;
    let sym = unsafe { libc::dlsym(handle, sym_name.as_ptr()) };
    if sym.is_null() {
        unsafe { libc::dlclose(handle) };
        return None;
    }

    type CudaRuntimeGetVersion = unsafe extern "C" fn(*mut i32) -> i32;
    let get_version: CudaRuntimeGetVersion = unsafe { std::mem::transmute(sym) };
    let mut version: i32 = 0;
    let result = unsafe { get_version(&mut version) };
    unsafe { libc::dlclose(handle) };

    if result != 0 {
        return None;
    }
    Some(version / 1000)
}

/// How to install cuDNN, which ONNX Runtime's CUDA execution provider links
/// against (`libcudnn.so.9`) but the CUDA toolkit does not include.
pub const CUDNN_INSTALL_HINT: &str = "Install cuDNN 9:\n  \
     Arch: sudo pacman -S cudnn\n  \
     Debian/Ubuntu/Fedora: install libcudnn9-cuda-12 or libcudnn9-cuda-13 \
     (matching your voxtype-onnx-cuda variant) from NVIDIA's CUDA repository";

/// Whether `libcudnn.so.9` can be loaded the way ONNX Runtime's CUDA provider
/// will load it: through the normal library search path, or from the
/// directory of the running binary, where the provider libraries live.
pub fn cudnn_available() -> bool {
    use std::ffi::CString;
    let beside_binary = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.canonicalize().ok())
        .and_then(|exe| exe.parent().map(|dir| dir.join("libcudnn.so.9")))
        .is_some_and(|lib| lib.exists());
    if beside_binary {
        return true;
    }
    ["libcudnn.so.9", "libcudnn.so"].iter().any(|name| {
        let Ok(cstr) = CString::new(*name) else {
            return false;
        };
        let handle = unsafe { libc::dlopen(cstr.as_ptr(), libc::RTLD_LAZY) };
        if handle.is_null() {
            return false;
        }
        unsafe { libc::dlclose(handle) };
        true
    })
}

/// Check for cuDNN before registering the CUDA execution provider. Without
/// it ONNX Runtime prints a raw "libcudnn.so.9: cannot open shared object
/// file" and silently runs on CPU; this says so plainly, once per process,
/// with the fix. Returns whether the CUDA provider can load.
pub fn cudnn_present_or_warn() -> bool {
    static WARNED: std::sync::Once = std::sync::Once::new();
    let present = cudnn_available();
    if !present {
        WARNED.call_once(|| {
            tracing::error!(
                "CUDA is installed but cuDNN (libcudnn.so.9) is missing, so the CUDA \
                 execution provider cannot load: falling back to CPU. {}",
                CUDNN_INSTALL_HINT
            );
        });
    }
    present
}

/// Print the binary the running daemon executes, as `setup gpu --status`
/// does. The package path is only what the next launch would use, and it is
/// wrong when a wrapper or manual install points somewhere else.
fn print_binary(next_launch: &Path) {
    let daemon = crate::daemon_status::read_pid_if_alive();
    match (daemon.and_then(binary::running_binary_path), daemon) {
        (Some(path), Some(pid)) => println!("  Binary: {} (daemon pid {})", path.display(), pid),
        _ => println!(
            "  Binary: {} (next launch, no daemon running)",
            next_launch.display()
        ),
    }
}

pub fn show_status() {
    println!("=== Voxtype ONNX Engine Status ===\n");

    if super::install_hint::running_from_nix() {
        let exe = binary::current_binary_path();
        let running = super::install_hint::running_nix_package();
        for line in super::install_hint::nix_status_lines(&exe, running) {
            println!("{line}");
        }
        if !running.starts_with("onnx") {
            println!(
                "\nTo use ONNX engines, {}.",
                super::install_hint::onnx_variant_hint()
            );
        }
        return;
    }

    if is_parakeet_active() {
        if let Some(backend) = detect_current_parakeet_backend() {
            println!("Active engine: Parakeet");
            println!("  Backend: {}", backend.display_name());
            print_binary(&Path::new(binary::LIB_DIR).join(backend.variant().binary_name()));
        }
    } else {
        println!("Active engine: Whisper");
        if let Some(variant) = detect_current_whisper_variant() {
            print_binary(&Path::new(binary::LIB_DIR).join(variant.binary_name()));
        }
    }

    println!("\nAvailable ONNX backends:");
    let available = detect_available_backends();
    let current = detect_current_parakeet_backend();

    if available.is_empty() {
        println!("  No ONNX binaries installed.");
        println!(
            "\n  To use ONNX engines, {}.",
            super::install_hint::onnx_variant_hint()
        );
    } else {
        for backend in [
            ParakeetBackend::Avx2,
            ParakeetBackend::Avx512,
            ParakeetBackend::Cuda12,
            ParakeetBackend::Cuda13,
            ParakeetBackend::Cuda,
            ParakeetBackend::Migraphx,
            ParakeetBackend::Custom,
        ] {
            let installed = available.contains(&backend);
            let active = current == Some(backend);
            let status = if active {
                "active"
            } else if installed {
                "installed"
            } else {
                "not installed"
            };
            println!("  {} - {}", backend.display_name(), status);
        }
    }

    // GPU detection for CUDA/MIGraphX
    println!();
    let gpus = binary::detect_gpus();
    let cpu = binary::detect_cpu();
    if gpus.nvidia {
        println!("NVIDIA GPU: detected");
    }
    if gpus.amd {
        println!("AMD GPU: detected");
    }
    if !gpus.nvidia && !gpus.amd {
        println!("GPU: not detected");
    }
    if (gpus.nvidia || gpus.amd) && !cpu.avx512 {
        println!("\nNote: ONNX GPU binaries (CUDA/MIGraphX) require AVX-512 CPU support.");
        println!("  Your CPU supports AVX2 only. Use ONNX (AVX2) for CPU-based inference,");
        println!("  or use the Whisper engine with Vulkan for GPU acceleration.");
    }

    println!();
    if !is_parakeet_active() && !available.is_empty() {
        println!("To enable ONNX engines:");
        println!("  sudo voxtype setup onnx --enable");
    } else if is_parakeet_active() {
        println!("To switch back to Whisper:");
        println!("  sudo voxtype setup onnx --disable");
    }
}

pub fn enable() -> anyhow::Result<()> {
    if super::install_hint::running_from_nix() {
        anyhow::bail!(
            "{}",
            super::install_hint::nix_switch_refusal(
                "setup onnx --enable",
                super::install_hint::nix_onnx_target(),
                super::install_hint::running_nix_package()
            )
        );
    }

    let available = detect_available_backends();
    if available.is_empty() {
        anyhow::bail!(
            "No ONNX binaries installed.\n\
             To fix this, {}.",
            super::install_hint::onnx_variant_hint()
        );
    }

    if is_parakeet_active() {
        println!("ONNX engine is already enabled.");
        if let Some(backend) = detect_current_parakeet_backend() {
            println!("  Current backend: {}", backend.display_name());
        }
        return Ok(());
    }

    let backend = detect_best_parakeet_backend()
        .ok_or_else(|| anyhow::anyhow!("No suitable ONNX backend found"))?;

    binary::switch_to(backend.variant())?;

    if super::systemd::regenerate_service_file()? {
        println!("Updated systemd service to use ONNX backend.");
    }

    println!("Switched to {} backend.", backend.display_name());
    println!();
    println!("Restart voxtype to use ONNX engines:");
    println!("  systemctl --user restart voxtype");

    Ok(())
}

pub fn disable() -> anyhow::Result<()> {
    if super::install_hint::running_from_nix() {
        anyhow::bail!(
            "{}",
            super::install_hint::nix_switch_refusal(
                "setup onnx --disable",
                Variant::WhisperAvx2,
                super::install_hint::running_nix_package()
            )
        );
    }

    if !is_parakeet_active() {
        println!("ONNX engine is not currently enabled (already using Whisper).");
        return Ok(());
    }

    let preferred = detect_current_parakeet_backend()
        .map(|b| b.whisper_equivalent())
        .unwrap_or(Variant::WhisperAvx2);

    let installed = binary::enumerate_installed();
    let target = if installed.contains(&preferred) {
        preferred
    } else {
        // Fall back to any installed Whisper variant in this preference order.
        let order = [
            Variant::WhisperAvx512,
            Variant::WhisperAvx2,
            Variant::WhisperVulkan,
            Variant::WhisperNative,
        ];
        let chosen = order
            .iter()
            .find(|v| installed.contains(v))
            .copied()
            .ok_or_else(|| anyhow::anyhow!("No Whisper backend found to switch to"))?;
        if chosen != preferred {
            eprintln!(
                "Note: {} not found, using {} instead",
                preferred.binary_name(),
                chosen.binary_name()
            );
        }
        chosen
    };

    binary::switch_to(target)?;

    if super::systemd::regenerate_service_file()? {
        println!("Updated systemd service to use Whisper backend.");
    }

    println!(
        "Switched to Whisper ({}) backend.",
        target.binary_name().trim_start_matches("voxtype-")
    );
    println!();
    println!("Restart voxtype to use Whisper:");
    println!("  systemctl --user restart voxtype");

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parakeet_backend_round_trip() {
        for b in [
            ParakeetBackend::Avx2,
            ParakeetBackend::Avx512,
            ParakeetBackend::Cuda12,
            ParakeetBackend::Cuda13,
            ParakeetBackend::Cuda,
            ParakeetBackend::Migraphx,
            ParakeetBackend::Custom,
        ] {
            assert_eq!(ParakeetBackend::from_variant(b.variant()), Some(b));
        }
    }

    #[test]
    fn parakeet_backend_binary_names() {
        assert_eq!(
            ParakeetBackend::Cuda12.variant().binary_name(),
            "voxtype-onnx-cuda-12"
        );
        assert_eq!(
            ParakeetBackend::Cuda13.variant().binary_name(),
            "voxtype-onnx-cuda-13"
        );
        assert_eq!(
            ParakeetBackend::Migraphx.variant().binary_name(),
            "voxtype-onnx-migraphx"
        );
    }

    #[test]
    fn whisper_variants_dont_resolve_to_parakeet() {
        for v in [
            Variant::WhisperAvx2,
            Variant::WhisperAvx512,
            Variant::WhisperVulkan,
            Variant::WhisperNative,
        ] {
            assert_eq!(ParakeetBackend::from_variant(v), None);
        }
    }

    #[test]
    fn whisper_equivalents_are_whisper() {
        for b in [
            ParakeetBackend::Avx2,
            ParakeetBackend::Avx512,
            ParakeetBackend::Cuda12,
            ParakeetBackend::Cuda13,
            ParakeetBackend::Cuda,
            ParakeetBackend::Migraphx,
            ParakeetBackend::Custom,
        ] {
            assert_eq!(b.whisper_equivalent().family(), EngineFamily::Whisper);
        }
    }

    /// A package layout in a tempdir with the given variant binaries present.
    fn lib_dir_with(variants: &[Variant]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for v in variants {
            std::fs::write(dir.path().join(v.binary_name()), b"").unwrap();
        }
        dir
    }

    fn statuses(
        dir: &tempfile::TempDir,
        avx512: bool,
        amd: bool,
        nvidia: bool,
    ) -> Vec<binary::VariantStatus> {
        binary::variant_statuses(
            dir.path(),
            &binary::Cpu { avx2: true, avx512 },
            &binary::Gpus {
                nvidia,
                amd,
                intel: false,
            },
            Some(Variant::WhisperAvx512),
        )
    }

    #[test]
    fn best_backend_found_from_package_layout_alone() {
        // `setup onnx --enable` run through a /usr/local wrapper: the running
        // binary is outside the package, but the package layout still holds
        // the variants the switch can target.
        let dir = lib_dir_with(&[
            Variant::WhisperAvx512,
            Variant::OnnxAvx2,
            Variant::OnnxAvx512,
            Variant::OnnxMigraphx,
        ]);
        assert_eq!(
            pick_best_backend(&statuses(&dir, true, true, false), None),
            Some(ParakeetBackend::Migraphx)
        );
    }

    #[test]
    fn best_backend_skips_gpu_variant_without_its_gpu() {
        let dir = lib_dir_with(&[
            Variant::OnnxAvx2,
            Variant::OnnxAvx512,
            Variant::OnnxMigraphx,
        ]);
        assert_eq!(
            pick_best_backend(&statuses(&dir, true, false, false), None),
            Some(ParakeetBackend::Avx512)
        );
        assert_eq!(
            pick_best_backend(&statuses(&dir, false, false, false), None),
            Some(ParakeetBackend::Avx2)
        );
    }

    #[test]
    fn best_backend_matches_host_cuda_major() {
        let dir = lib_dir_with(&[Variant::OnnxAvx2, Variant::OnnxCuda12, Variant::OnnxCuda13]);
        let s = statuses(&dir, true, false, true);
        assert_eq!(
            pick_best_backend(&s, Some(12)),
            Some(ParakeetBackend::Cuda12)
        );
        assert_eq!(
            pick_best_backend(&s, Some(13)),
            Some(ParakeetBackend::Cuda13)
        );
    }

    #[test]
    fn best_backend_none_without_onnx_binaries() {
        let dir = lib_dir_with(&[Variant::WhisperAvx2, Variant::WhisperVulkan]);
        assert_eq!(
            pick_best_backend(&statuses(&dir, true, true, true), None),
            None
        );
    }

    #[test]
    fn is_parakeet_active_does_not_panic() {
        let _ = is_parakeet_active();
    }

    #[test]
    fn detect_available_backends_does_not_panic() {
        // Smoke test only — the function walks /usr/lib/voxtype/ on
        // package installs and inspects /proc/self/exe on source builds,
        // and the count of returned backends is bounded by whatever the
        // host actually has installed (0 on a minimal CI runner, up to
        // every ParakeetBackend variant on a fully-provisioned dev box).
        // An earlier `len() <= 5` upper bound dated from before the v0.7.0
        // CUDA 12/13 split and MIGraphX rename and started failing on
        // dev boxes with the full variant set installed.
        let _ = detect_available_backends();
    }

    #[test]
    fn test_backend_enum_equality() {
        assert_eq!(ParakeetBackend::Avx2, ParakeetBackend::Avx2);
        assert_ne!(ParakeetBackend::Avx2, ParakeetBackend::Avx512);
        assert_ne!(ParakeetBackend::Avx512, ParakeetBackend::Cuda12);
        assert_ne!(ParakeetBackend::Cuda12, ParakeetBackend::Cuda13);
    }

    #[test]
    fn test_backend_clone() {
        let backend = ParakeetBackend::Cuda12;
        let cloned = backend;
        assert_eq!(backend, cloned);
    }
}
